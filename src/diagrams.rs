use crate::{Error, Result};
use axum::{
    Json,
    http::{StatusCode, header},
    response::IntoResponse,
};
use serde::Deserialize;
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::Semaphore, time::timeout};

static RENDERERS: Semaphore = Semaphore::const_new(2);

#[derive(Deserialize)]
pub struct Diagram {
    source: String,
}

pub async fn plantuml(Json(Diagram { source }): Json<Diagram>) -> Result<impl IntoResponse> {
    if source.len() > 64000 {
        return Err(Error::bad("図のソースが長すぎます"));
    }
    let _permit = RENDERERS.try_acquire().map_err(|_| {
        Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "図の描画が混み合っています",
        )
    })?;
    let jar =
        std::env::var_os("PLANTUML_JAR").unwrap_or_else(|| "/opt/plantuml/plantuml.jar".into());
    let source = if source
        .lines()
        .any(|line| line.trim_start().starts_with("@start"))
    {
        source
    } else {
        format!("@startuml\n{source}\n@enduml\n")
    };
    let rendered = timeout(Duration::from_secs(10), async {
        let mut command = Command::new("java");
        command.env_clear();
        for key in ["PATH", "SystemRoot"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        let mut child = command
            .args([
                "-Xmx128m",
                "-Djava.awt.headless=true",
                "-DPLANTUML_SECURITY_PROFILE=SANDBOX",
                "-jar",
            ])
            .arg(jar)
            .args(["-pipe", "-tpng", "-charset", "UTF-8", "-failfast2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let (_, output) = tokio::try_join!(
            async {
                stdin.write_all(source.as_bytes()).await?;
                drop(stdin);
                Ok(())
            },
            child.wait_with_output(),
        )?;
        Ok::<_, std::io::Error>(output)
    })
    .await;
    match rendered {
        Ok(Ok(output))
            if output.status.success() && output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") =>
        {
            Ok(([(header::CONTENT_TYPE, "image/png")], output.stdout))
        }
        _ => Err(Error::bad("PlantUML の図を描画できませんでした")),
    }
}
