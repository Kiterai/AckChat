use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    ChatGPT,
    Claude,
}

impl Provider {
    pub fn id(self) -> &'static str {
        match self {
            Self::ChatGPT => "chatgpt",
            Self::Claude => "claude",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ChatGPT => "ChatGPT",
            Self::Claude => "Claude",
        }
    }
}

pub struct Conversation {
    pub origin: String,
    pub title: String,
    pub turns: Vec<Turn>,
}

#[derive(Serialize)]
pub struct Turn {
    id: Uuid,
    parent_id: Option<Uuid>,
    prompt: String,
    answer: String,
    model: Option<String>,
    created_at: Value,
    responded_at: Value,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

struct Message {
    role: Role,
    parent: Option<usize>,
    text: String,
    model: Option<String>,
    timestamp: Value,
}

struct SourceNode<'a> {
    parent: Option<usize>,
    timestamp: &'a Value,
    message: Option<Message>,
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

fn clean(text: &str) -> String {
    text.replace('\0', "\u{fffd}")
}

pub fn parse(provider: Provider, input: Vec<Value>) -> Result<(Vec<Conversation>, usize)> {
    let mut conversations = Vec::new();
    let mut unsupported = 0;
    let mut remaining = super::IMPORT_LIMIT;
    for source in input {
        let (origin, title, messages) = match provider {
            Provider::ChatGPT => (
                text(&source["id"]).or_else(|| text(&source["conversation_id"])),
                text(&source["title"]),
                chatgpt_messages(&source)?,
            ),
            Provider::Claude => (
                text(&source["uuid"]),
                text(&source["name"]),
                claude_messages(&source)?,
            ),
        };
        if messages.is_empty() {
            unsupported += 1;
            continue;
        }
        let origin = match origin {
            Some(id) if id.len() <= 256 && !id.contains('\0') => id.to_owned(),
            Some(_) => return Err(Error::bad("会話のIDが無効です")),
            None => {
                // Some exports omit the conversation ID; still make exact re-imports idempotent.
                format!("sha256:{:x}", Sha256::digest(source.to_string()))
            }
        };
        let title: String = clean(
            title
                .or_else(|| {
                    messages
                        .iter()
                        .find(|message| message.role == Role::User)
                        .map(|message| message.text.trim())
                })
                .unwrap_or(provider.name()),
        )
        .chars()
        .take(160)
        .collect();
        let turns = to_turns(messages, &mut remaining)?;
        conversations.push(Conversation {
            origin,
            title,
            turns,
        });
    }
    Ok((conversations, unsupported))
}

fn chatgpt_messages(source: &Value) -> Result<Vec<Message>> {
    let mapping = source["mapping"]
        .as_object()
        .ok_or(Error::bad("ChatGPTの会話データの形式が無効です"))?;
    let ids: HashMap<_, _> = mapping.keys().map(String::as_str).zip(0..).collect();
    let nodes = mapping
        .values()
        .map(|node| {
            let message = &node["message"];
            SourceNode {
                parent: node["parent"].as_str().and_then(|id| ids.get(id).copied()),
                timestamp: &message["create_time"],
                message: chatgpt_message(message),
            }
        })
        .collect();
    flatten(
        nodes,
        source["current_node"]
            .as_str()
            .and_then(|id| ids.get(id).copied()),
    )
}

fn chatgpt_message(message: &Value) -> Option<Message> {
    let role = match message["author"]["role"].as_str()? {
        "user" => Role::User,
        "assistant"
            if message["recipient"].as_str().unwrap_or("all") == "all"
                && message["channel"] != "analysis" =>
        {
            Role::Assistant
        }
        _ => return None,
    };
    if message["metadata"]["is_visually_hidden_from_conversation"] == true {
        return None;
    }
    let parts = message["content"]["parts"].as_array()?;
    let text = parts.iter().filter_map(text).collect::<Vec<_>>().join("\n");
    if text.is_empty() {
        return None;
    }
    let timestamp = message["create_time"]
        .as_f64()
        .filter(|seconds| (-62_135_596_800.0..253_402_300_800.0).contains(seconds))
        .map(Value::from)
        .unwrap_or_default();
    Some(Message {
        role,
        parent: None,
        text: clean(&text),
        timestamp,
        model: text_value(&message["metadata"]["model_slug"]),
    })
}

fn text_value(value: &Value) -> Option<String> {
    text(value).map(clean)
}

fn claude_messages(source: &Value) -> Result<Vec<Message>> {
    let history = source["chat_messages"]
        .as_array()
        .ok_or(Error::bad("Claudeの会話データの形式が無効です"))?;
    let ids: HashMap<_, _> = history
        .iter()
        .enumerate()
        .filter_map(|(index, message)| message["uuid"].as_str().map(|id| (id, index)))
        .collect();
    let nodes = history
        .iter()
        .enumerate()
        .map(|(index, message)| SourceNode {
            parent: match message.get("parent_message_uuid") {
                Some(parent) => parent.as_str().and_then(|id| ids.get(id).copied()),
                None => index.checked_sub(1), // Older Claude exports list messages in thread order.
            },
            timestamp: &message["created_at"],
            message: claude_message(message, &source["model"]),
        })
        .collect();
    flatten(
        nodes,
        source["current_leaf_message_uuid"]
            .as_str()
            .and_then(|id| ids.get(id).copied()),
    )
}

fn claude_message(message: &Value, model: &Value) -> Option<Message> {
    let role = match message["sender"].as_str()? {
        "human" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let blocks = message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| text(&block["text"]))
        .collect::<Vec<_>>();
    let body = if blocks.is_empty() {
        text(&message["text"])?.to_owned()
    } else {
        blocks.join("\n")
    };
    let timestamp = message["created_at"]
        .as_str()
        .filter(|timestamp| timestamp.as_bytes().get(10) == Some(&b'T'))
        .map(Value::from)
        .unwrap_or_default();
    Some(Message {
        role,
        parent: None,
        text: clean(&body),
        model: text_value(&message["model"]).or_else(|| text_value(model)),
        timestamp,
    })
}

// Traverse both providers' trees in parent-first order, linking across invisible messages.
fn flatten(mut nodes: Vec<SourceNode<'_>>, mut current: Option<usize>) -> Result<Vec<Message>> {
    let root = nodes.len();
    let mut children = vec![Vec::new(); root + 1];
    for (index, node) in nodes.iter().enumerate() {
        children[node.parent.unwrap_or(root)].push(index);
    }
    let mut active = HashSet::new();
    while let Some(index) = current {
        if !active.insert(index) {
            break;
        }
        current = nodes[index].parent;
    }
    for siblings in &mut children {
        siblings.sort_by(|left, right| {
            let (a, b) = (nodes[*left].timestamp, nodes[*right].timestamp);
            active
                .contains(left)
                .cmp(&active.contains(right))
                .then_with(|| {
                    a.as_f64()
                        .unwrap_or_default()
                        .total_cmp(&b.as_f64().unwrap_or_default())
                })
                .then_with(|| a.as_str().cmp(&b.as_str()))
        });
    }
    let mut messages = Vec::new();
    let mut visited = 0;
    let mut stack = vec![(root, None)];
    while let Some((index, mut parent)) = stack.pop() {
        if index != root {
            visited += 1;
            if let Some(mut message) = nodes[index].message.take() {
                message.parent = parent;
                parent = Some(messages.len());
                messages.push(message);
            }
        }
        stack.extend(children[index].iter().rev().map(|child| (*child, parent)));
    }
    if visited != root {
        return Err(Error::bad("会話の分岐が循環しています"));
    }
    Ok(messages)
}

fn to_turns(messages: Vec<Message>, remaining: &mut usize) -> Result<Vec<Turn>> {
    let mut answered = HashSet::new();
    let mut followed_by_prompt = HashSet::new();
    for message in &messages {
        if let Some(parent) = message.parent {
            match message.role {
                Role::Assistant => answered.insert(parent),
                Role::User => followed_by_prompt.insert(parent),
            };
        }
    }
    let mut turns = Vec::new();
    let mut turn_for_message = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        let parent = message.parent.map(|id| &messages[id]);
        let (user, assistant, previous) = match message.role {
            Role::User if answered.contains(&index) && !followed_by_prompt.contains(&index) => {
                continue;
            }
            Role::User => (Some(message), None, message.parent),
            Role::Assistant => match parent.filter(|message| message.role == Role::User) {
                Some(user) => (Some(user), Some(message), user.parent),
                None => (None, Some(message), message.parent),
            },
        };
        let prompt = user.map_or("", |message| message.text.as_str());
        let answer = assistant.map_or("", |message| message.text.as_str());
        let model = assistant.and_then(|message| message.model.as_ref());
        *remaining = remaining
            .checked_sub(prompt.len() + answer.len() + model.map_or(0, String::len))
            .ok_or(Error::bad("展開後の会話データが大きすぎます"))?;
        let id = Uuid::new_v4();
        turns.push(Turn {
            id,
            parent_id: previous.and_then(|index| turn_for_message.get(&index).copied()),
            prompt: prompt.to_owned(),
            answer: answer.to_owned(),
            model: model.cloned(),
            created_at: user
                .map(|message| message.timestamp.clone())
                .unwrap_or_default(),
            responded_at: assistant
                .map(|message| message.timestamp.clone())
                .unwrap_or_default(),
        });
        turn_for_message.insert(index, id);
    }
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn chatgpt_keeps_alternatives_and_links_across_hidden_messages() {
        let user =
            |prompt| json!({ "author": { "role": "user" }, "content": { "parts": [prompt] } });
        let answer =
            |body| json!({ "author": { "role": "assistant" }, "content": { "parts": [body] } });
        let history = json!({
            "id": "chatgpt",
            "current_node": "continued",
            "mapping": {
                "prompt": { "message": user("質問") },
                "selected": { "parent": "prompt", "message": answer("選択中") },
                "other": { "parent": "prompt", "message": answer("別の回答") },
                "hidden": { "parent": "selected", "message": { "author": { "role": "tool" } } },
                "continued": { "parent": "hidden", "message": user("続き") }
            }
        });
        let (conversations, skipped) = parse(Provider::ChatGPT, vec![history]).ok().unwrap();
        assert_eq!(skipped, 0);
        let turns = &conversations[0].turns;
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0].answer, "別の回答");
        assert_eq!(turns[1].answer, "選択中");
        assert_eq!(turns[2].prompt, "続き");
        assert_eq!(turns[2].parent_id, Some(turns[1].id));
    }

    #[test]
    fn claude_accepts_older_linear_exports_and_omits_thinking() {
        let history = json!({
            "uuid": "claude",
            "chat_messages": [
                { "sender": "human", "text": "質問" },
                { "sender": "assistant", "text": "", "content": [
                    { "type": "thinking", "thinking": "非表示" },
                    { "type": "text", "text": "回答" }
                ] },
                { "sender": "human", "text": "続き" }
            ],
        });
        let (conversations, _) = parse(Provider::Claude, vec![history]).ok().unwrap();
        let turns = &conversations[0].turns;
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].prompt, "質問");
        assert_eq!(turns[0].answer, "回答");
        assert_eq!(turns[1].parent_id, Some(turns[0].id));
    }
}
