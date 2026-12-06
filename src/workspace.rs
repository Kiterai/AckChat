use crate::{App, Error, Result};
use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{env, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
    time::{sleep, timeout},
};
use uuid::Uuid;

const WORKER: &str = include_str!("workspace.py");
pub const SCRIPT_LIMIT: usize = 32_768;
const FILE_LIMIT: usize = 8 * 1024 * 1024;
const MEDIA_LIMIT: usize = 1024 * 1024;
const OUTPUT_LIMIT: u64 = 12 * 1024 * 1024;
const EXEC_TIMEOUT: Duration = Duration::from_secs(30);
const START_INTERRUPTED: &str = "Workspace container startup was interrupted";

pub struct Workspaces {
    cpus: String,
    memory: String,
    storage: String,
    pids: String,
    image: String,
    slots: Arc<Semaphore>,
}

fn env_value<T: std::str::FromStr>(
    name: &'static str,
    default: T,
    valid: impl FnOnce(&T) -> bool,
) -> std::result::Result<T, String> {
    let value = match env::var(name) {
        Ok(text) => text.parse().map_err(|_| format!("{name} の値が無効です"))?,
        Err(env::VarError::NotPresent) => default,
        Err(_) => return Err(format!("{name} の値が無効です")),
    };
    if valid(&value) {
        Ok(value)
    } else {
        Err(format!("{name} の値が範囲外です"))
    }
}

impl Workspaces {
    pub fn from_env() -> std::result::Result<Self, String> {
        let cpus = env_value("ACKCHAT_SANDBOX_CPUS", 1.0_f64, |n| {
            n.is_finite() && *n >= 0.01
        })?;
        let memory = env_value("ACKCHAT_SANDBOX_MEMORY_MB", 512_u64, |n| {
            (6..=u64::MAX / 1_000_000).contains(n)
        })?;
        let storage = env_value("ACKCHAT_SANDBOX_STORAGE_MB", 2000_u64, |n| {
            (1..=u64::MAX / 1_000_000).contains(n)
        })?;
        let pids = env_value("ACKCHAT_SANDBOX_PIDS", 8_u32, |n| *n >= 4)?;
        let slots = env_value("ACKCHAT_SANDBOX_CONCURRENCY", 4_usize, |n| {
            (1..=Semaphore::MAX_PERMITS).contains(n)
        })?;
        let image = env_value(
            "ACKCHAT_SANDBOX_IMAGE",
            "python:3.13-slim-bookworm".to_owned(),
            |s| !s.is_empty() && !s.starts_with('-') && !s.contains(char::is_whitespace),
        )?;
        Ok(Self {
            cpus: cpus.to_string(),
            memory: (memory * 1_000_000).to_string(),
            storage: format!(
                "/work:rw,nosuid,nodev,noexec,mode=1777,size={}",
                storage * 1_000_000
            ),
            pids: pids.to_string(),
            image,
            slots: Arc::new(Semaphore::new(slots)),
        })
    }

    fn docker_run(&self, name: &str) -> Command {
        let mut command = docker();
        command.args([
            "run",
            "--detach",
            "--rm",
            "--init",
            "--name",
            name,
            "--network",
            "none",
            "--ipc",
            "none",
            "--read-only",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--log-driver",
            "none",
            "--user",
            "65534:65534",
            "--ulimit",
            "core=0:0",
            "--cpus",
            &self.cpus,
            "--memory",
            &self.memory,
            "--memory-swap",
            &self.memory,
            "--pids-limit",
            &self.pids,
            "--tmpfs",
            &self.storage,
            "--workdir",
            "/work",
            "--env",
            "HOME=/work",
            "--env",
            "TMPDIR=/work",
            "--entrypoint",
            "python",
            &self.image,
            "-I",
            "-B",
            "-c",
            "import time; time.sleep(1800)",
        ]);
        command
    }
}

fn docker() -> Command {
    let mut command = Command::new("docker");
    command.kill_on_drop(true);
    command
}

struct Container {
    name: String,
    _slot: OwnedSemaphorePermit,
    starting: Option<JoinHandle<StartOutcome>>,
    outcome: StartOutcome,
}

#[derive(Clone, Copy)]
enum StartOutcome {
    Unavailable(&'static str),
    Failed(&'static str),
    Running,
}

impl Container {
    async fn start_outcome(&mut self) -> StartOutcome {
        if let Some(starting) = &mut self.starting {
            self.outcome = starting.await.unwrap_or_else(|error| {
                eprintln!("workspace Docker startup task: {error}");
                StartOutcome::Failed(START_INTERRUPTED)
            });
            self.starting = None;
        }
        self.outcome
    }

    async fn remove(mut self) {
        if matches!(self.start_outcome().await, StartOutcome::Unavailable(_)) {
            return;
        }
        // Retain the slot while removal is unconfirmed, including a daemon outage.
        loop {
            let result = timeout(
                Duration::from_secs(5),
                docker().args(["rm", "-f", &self.name]).output(),
            )
            .await;
            match result {
                Ok(Ok(output))
                    if output.status.success()
                        || String::from_utf8_lossy(&output.stderr)
                            .contains("No such container") =>
                {
                    return;
                }
                // There could not have been a container if the CLI did not exist.
                Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => return,
                _ => sleep(Duration::from_secs(2)).await,
            }
        }
    }
}

async fn check_engine() -> std::result::Result<(), &'static str> {
    // Retry only the read-only check. A timed-out `docker run` may have created a container.
    let info = || async {
        docker()
            .args(["info", "--format", "{{json .}}"])
            .output()
            .await
    };
    let result = match timeout(Duration::from_secs(5), info()).await {
        Ok(result) => Ok(result),
        Err(_) => {
            eprintln!("workspace Docker info timed out; retrying once");
            timeout(Duration::from_secs(10), info()).await
        }
    };
    let output = match result {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            eprintln!("workspace Docker info: {error}");
            return Err(if error.kind() == std::io::ErrorKind::NotFound {
                "Docker CLI was not found on the AckChat server"
            } else {
                "Could not run Docker CLI on the AckChat server"
            });
        }
        Err(_) => {
            eprintln!("workspace Docker info timed out again");
            return Err("Docker Engine did not respond to the workspace readiness check");
        }
    };
    if !output.status.success() {
        eprintln!(
            "workspace Docker info: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        return Err(
            "AckChat could not connect to Docker Engine; check the Docker socket and server logs",
        );
    }
    let info = serde_json::from_slice(&output.stdout).map_err(|error| {
        eprintln!("workspace Docker info: invalid JSON: {error}");
        "Docker CLI returned invalid engine information; check the AckChat server logs"
    })?;
    check_engine_info(&info).inspect_err(|error| eprintln!("workspace Docker info: {error}"))
}

fn check_engine_info(info: &Value) -> std::result::Result<(), &'static str> {
    if info["OSType"] != "linux" {
        return Err("Workspace containers require Docker Engine in Linux container mode");
    }
    for (name, error) in [
        (
            "MemoryLimit",
            "Docker Engine cannot enforce workspace memory limits",
        ),
        (
            "SwapLimit",
            "Docker Engine cannot enforce workspace swap limits",
        ),
        (
            "PidsLimit",
            "Docker Engine cannot enforce workspace PID limits",
        ),
    ] {
        if info[name] != true {
            return Err(error);
        }
    }
    if info["CpuCfsQuota"] != true && info["CPUCfsQuota"] != true {
        return Err("Docker Engine cannot enforce workspace CPU limits");
    }
    Ok(())
}

#[derive(Default)]
pub struct Workspace {
    container: Option<Container>,
    failed: bool,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(container) = self.container.take() {
            tokio::spawn(container.remove());
        }
    }
}

impl Workspace {
    pub async fn finish(&mut self) {
        if let Some(container) = self.container.take() {
            // A temporarily unavailable engine must not prevent the turn from being finalized.
            let _ = timeout(Duration::from_secs(6), tokio::spawn(container.remove())).await;
        }
    }

    pub async fn run(&mut self, app: &App, turn: Uuid, name: &str, input: Value) -> Value {
        let result = self.execute(&app.workspaces, turn, name, &input).await;
        match result {
            Ok(value) if value.get("error").is_some() => value,
            Ok(value) if name == "file_save" => save(app, turn, value)
                .await
                .unwrap_or_else(|error| json!({ "error": error })),
            Ok(value) => value,
            Err(error) => json!({ "error": error }),
        }
    }

    async fn execute(
        &mut self,
        settings: &Workspaces,
        turn: Uuid,
        name: &str,
        input: &Value,
    ) -> std::result::Result<Value, &'static str> {
        if self.failed {
            return Err("The workspace is unavailable for this response");
        }
        let bytes = serde_json::to_vec(input).map_err(|_| "Invalid tool input")?;
        if !input.is_object() || bytes.len() > 256 * 1024 {
            return Err("Invalid or oversized tool input");
        }
        if self.container.is_none() {
            let slot = settings
                .slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| "Workspace service is unavailable")?;
            let name = format!("ackchat-{turn}-{}", Uuid::new_v4());
            let mut command = settings.docker_run(&name);
            let starting = tokio::spawn(async move {
                if let Err(error) = check_engine().await {
                    return StartOutcome::Unavailable(error);
                }
                match timeout(Duration::from_secs(120), command.output()).await {
                    Ok(Ok(output)) if output.status.success() => StartOutcome::Running,
                    Ok(Ok(output)) => {
                        eprintln!(
                            "workspace Docker start: {}",
                            String::from_utf8_lossy(&output.stderr).trim()
                        );
                        StartOutcome::Failed(
                            "Docker rejected workspace container startup; check the AckChat server logs",
                        )
                    }
                    Ok(Err(error)) => {
                        eprintln!("workspace Docker start: {error}");
                        StartOutcome::Failed(
                            "Could not run the Docker container startup command; check the AckChat server logs",
                        )
                    }
                    Err(_) => {
                        eprintln!("workspace Docker start timed out");
                        StartOutcome::Failed(
                            "Workspace container startup timed out; check Docker Engine and the workspace image",
                        )
                    }
                }
            });
            self.container = Some(Container {
                name,
                _slot: slot,
                starting: Some(starting),
                outcome: StartOutcome::Failed(START_INTERRUPTED),
            });
        }
        let container = self.container.as_mut().unwrap();
        let result = match container.start_outcome().await {
            StartOutcome::Running => execute(&container.name, name, &bytes).await,
            StartOutcome::Unavailable(error) | StartOutcome::Failed(error) => Err(error),
        };
        if result.is_err() {
            self.failed = true;
            self.finish().await;
        }
        result
    }
}

async fn execute(
    container: &str,
    name: &str,
    input: &[u8],
) -> std::result::Result<Value, &'static str> {
    let run = async {
        let mut child = docker()
            .args([
                "exec", "-i", container, "python", "-I", "-B", "-c", WORKER, name,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Could not run the workspace tool")?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap().take(OUTPUT_LIMIT + 1);
        let mut bytes = Vec::new();
        let (_, size) = tokio::try_join!(
            async move { stdin.write_all(input).await },
            stdout.read_to_end(&mut bytes),
        )
        .map_err(|_| "Could not read the workspace tool result")?;
        if size as u64 > OUTPUT_LIMIT {
            return Err("Workspace tool result is too large");
        }
        if !child.wait().await.is_ok_and(|status| status.success()) {
            return Err("The workspace tool stopped unexpectedly");
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid workspace tool result")
    };
    timeout(EXEC_TIMEOUT, run)
        .await
        .map_err(|_| "The workspace tool timed out")?
}

pub fn media(result: &Value, anthropic: bool) -> Option<Value> {
    let media_type = result["media_type"].as_str()?;
    let data = result["media"].as_str()?;
    if data.len() > MEDIA_LIMIT.div_ceil(3) * 4 {
        return None;
    }
    let block = match (media_type, anthropic) {
        ("application/pdf", true) => json!({
            "type": "document", "source": { "type": "base64", "media_type": media_type, "data": data }
        }),
        ("application/pdf", false) => json!({
            "type": "input_file", "filename": "document.pdf", "file_data": format!("data:{media_type};base64,{data}")
        }),
        ("image/png" | "image/jpeg" | "image/gif" | "image/webp", true) => json!({
            "type": "image", "source": { "type": "base64", "media_type": media_type, "data": data }
        }),
        ("image/png" | "image/jpeg" | "image/gif" | "image/webp", false) => json!({
            "type": "input_image", "detail": "auto", "image_url": format!("data:{media_type};base64,{data}")
        }),
        _ => return None,
    };
    Some(json!([block]))
}

async fn save(app: &App, turn: Uuid, value: Value) -> std::result::Result<Value, &'static str> {
    let name = value["name"]
        .as_str()
        .filter(|name| {
            !matches!(*name, "" | "." | "..")
                && name.len() <= 255
                && !name.contains(['/', '\\', ':'])
                && !name.contains(char::is_control)
        })
        .ok_or("Invalid download filename")?;
    let encoded = value["data"]
        .as_str()
        .filter(|data| data.len() <= FILE_LIMIT.div_ceil(3) * 4)
        .ok_or("Invalid or oversized file")?;
    let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid file data")?;
    let size = bytes.len();
    if size > FILE_LIMIT {
        return Err("File is too large to save");
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO turn_files (id, turn_id, name, content) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(turn)
        .bind(name)
        .bind(bytes)
        .execute(&app.db)
        .await
        .map_err(|_| "Could not save the file")?;
    Ok(json!({ "name": name, "size": size, "saved": true }))
}

pub async fn download(State(app): State<App>, Path(id): Path<Uuid>) -> Result<impl IntoResponse> {
    let (name, bytes): (String, Vec<u8>) =
        sqlx::query_as("SELECT name, content FROM turn_files WHERE id = $1")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(Error::missing)?;
    let filename: String = name
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    let disposition = format!("attachment; filename*=UTF-8''{filename}");
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ]
        .map(|(key, value)| (key, value.to_owned())),
        bytes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_engine_requires_linux_and_each_resource_limit() {
        let mut info = json!({
            "OSType": "linux",
            "MemoryLimit": true,
            "SwapLimit": true,
            "PidsLimit": true,
            "CPUCfsQuota": true,
        });
        assert_eq!(check_engine_info(&info), Ok(()));

        for (key, expected) in [
            ("OSType", "Linux"),
            ("MemoryLimit", "memory"),
            ("SwapLimit", "swap"),
            ("PidsLimit", "PID"),
            ("CPUCfsQuota", "CPU"),
        ] {
            let mut unsupported = info.clone();
            unsupported.as_object_mut().unwrap().remove(key);
            assert!(
                check_engine_info(&unsupported)
                    .unwrap_err()
                    .contains(expected)
            );
        }
        info["CPUCfsQuota"] = false.into();
        info["CpuCfsQuota"] = true.into();
        assert_eq!(check_engine_info(&info), Ok(()));
    }

    #[test]
    fn media_results_use_the_provider_content_format() {
        let image = json!({ "media_type": "image/png", "media": "AQID" });
        assert_eq!(media(&image, true).unwrap()[0]["source"]["data"], "AQID");
        assert_eq!(
            media(&image, false).unwrap()[0]["image_url"],
            "data:image/png;base64,AQID"
        );
        let pdf = json!({ "media_type": "application/pdf", "media": "AQID" });
        assert_eq!(media(&pdf, true).unwrap()[0]["type"], "document");
        assert_eq!(media(&pdf, false).unwrap()[0]["type"], "input_file");
        assert!(
            media(
                &json!({ "media_type": "text/html", "media": "AQID" }),
                false
            )
            .is_none()
        );
    }
}
