use super::{TOOL_CALL_LIMIT, ToolRound, TurnOutput};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn request_body(
    model: &str,
    messages: &[Value],
    instructions: &str,
    tools: &[Value],
    effort: Option<&str>,
    title: bool,
) -> Value {
    let mut body = json!({
        "model": model,
        "stream": true,
        "messages": chat_messages(messages, instructions)
    });
    // Responses-native tools have no function definition to send to Chat Completions.
    let tools: Vec<_> = tools
        .iter()
        .filter(|tool| tool["type"] == "function")
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["parameters"]
                }
            })
        })
        .collect();
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    if title {
        body["max_completion_tokens"] = json!(256);
    }
    body
}

fn chat_messages(items: &[Value], instructions: &str) -> Vec<Value> {
    let mut messages = Vec::new();
    if !instructions.is_empty() {
        messages.push(json!({ "role": "system", "content": instructions }));
    }
    let mut assistant_text = String::new();
    let mut reasoning_content = None;
    let mut calls = Vec::new();
    let mut media = Vec::new();
    for item in items {
        match item["type"].as_str() {
            Some("message") if item["role"] == "assistant" => {
                flush_media(&mut messages, &mut media);
                if let Some(reasoning) = item["reasoning_content"].as_str() {
                    reasoning_content = Some(reasoning);
                }
                if let Some(parts) = item["content"].as_array() {
                    for part in parts {
                        if let Some(text) =
                            part["text"].as_str().or_else(|| part["refusal"].as_str())
                        {
                            assistant_text.push_str(text);
                        }
                    }
                }
            }
            Some("function_call") => {
                flush_media(&mut messages, &mut media);
                let mut call = json!({
                    "type": "function", "id": item["call_id"],
                    "function": { "name": item["name"], "arguments": item["arguments"] }
                });
                if let Some(extra) = item.get("extra_content") {
                    call["extra_content"] = extra.clone();
                }
                calls.push(call);
            }
            Some("function_call_output") => {
                flush_assistant(
                    &mut messages,
                    &mut assistant_text,
                    &mut reasoning_content,
                    &mut calls,
                );
                let content = if let Some(parts) = item["output"].as_array() {
                    media.extend(parts.iter().filter_map(media_part));
                    "The file content is attached in the following user message."
                } else {
                    item["output"].as_str().unwrap_or_default()
                };
                messages.push(
                    json!({ "role": "tool", "tool_call_id": item["call_id"], "content": content }),
                );
            }
            None if item["role"].is_string() => {
                flush_assistant(
                    &mut messages,
                    &mut assistant_text,
                    &mut reasoning_content,
                    &mut calls,
                );
                flush_media(&mut messages, &mut media);
                messages.push(item.clone());
            }
            _ => (),
        }
    }
    flush_assistant(
        &mut messages,
        &mut assistant_text,
        &mut reasoning_content,
        &mut calls,
    );
    flush_media(&mut messages, &mut media);
    messages
}

fn flush_assistant(
    messages: &mut Vec<Value>,
    text: &mut String,
    reasoning_content: &mut Option<&str>,
    calls: &mut Vec<Value>,
) {
    let reasoning_content = reasoning_content.take();
    if !text.is_empty() || !calls.is_empty() {
        let content = (!text.is_empty()).then(|| std::mem::take(text));
        let mut message = json!({ "role": "assistant", "content": content });
        if !calls.is_empty() {
            message["tool_calls"] = json!(std::mem::take(calls));
            if let Some(reasoning) = reasoning_content {
                message["reasoning_content"] = json!(reasoning);
            }
        }
        messages.push(message);
    }
}

fn flush_media(messages: &mut Vec<Value>, media: &mut Vec<Value>) {
    if !media.is_empty() {
        messages.push(json!({ "role": "user", "content": std::mem::take(media) }));
    }
}

fn media_part(part: &Value) -> Option<Value> {
    match part["type"].as_str()? {
        "input_image" => Some(json!({
            "type": "image_url", "image_url": { "url": part["image_url"], "detail": part["detail"] }
        })),
        "input_file" => Some(json!({
            "type": "file", "file": { "filename": part["filename"], "file_data": part["file_data"] }
        })),
        _ => None,
    }
}

#[derive(Default)]
pub(super) struct Stream {
    positions: HashMap<u64, usize>,
    reasoning_content: Option<String>,
}

impl Stream {
    pub(super) fn observe(
        &mut self,
        delta: &Value,
        tools: &[Value],
        round: &mut ToolRound,
        search_provider: Option<&str>,
        output: &mut TurnOutput,
    ) -> Result<bool, &'static str> {
        if let Some(part) = delta["reasoning_content"].as_str() {
            round.bytes += part.len();
            self.reasoning_content
                .get_or_insert_with(String::new)
                .push_str(part);
        }
        let Some(calls) = delta["tool_calls"].as_array() else {
            return Ok(false);
        };
        let mut changed = false;
        for call in calls {
            let next_position = round.items.len();
            let indexed = call["index"].as_u64();
            let position = if let Some(index) = indexed {
                *self.positions.entry(index).or_insert(next_position)
            } else if let Some(id) = call["id"].as_str().filter(|id| !id.is_empty()) {
                // Gemini can send tool calls with an ID but no streaming index.
                round
                    .items
                    .iter()
                    .position(|item| item["call_id"] == id)
                    .unwrap_or(next_position)
            } else {
                return Err("ツール呼び出しの位置がありません");
            };
            if position == next_position {
                round.items.push(
                    json!({ "type": "function_call", "call_id": "", "name": "", "arguments": "" }),
                );
            }
            if round.items.len() > TOOL_CALL_LIMIT {
                return Err("ツール呼び出しの上限を超えました");
            }
            let item = &mut round.items[position];
            for (field, value) in [
                ("call_id", &call["id"]),
                ("name", &call["function"]["name"]),
                ("arguments", &call["function"]["arguments"]),
            ] {
                if let Some(part) = value.as_str() {
                    round.bytes += part.len();
                    if let Some(Value::String(text)) = item.get_mut(field) {
                        if indexed.is_some() || field != "call_id" || text.is_empty() {
                            text.push_str(part);
                        }
                    }
                }
            }
            // Replay provider metadata such as Gemini's thought signature with the same call.
            if let Some(extra) = call.get("extra_content").filter(|extra| extra.is_object()) {
                round.bytes += extra.to_string().len();
                item["extra_content"] = extra.clone();
            }
            if declared(tools, item) {
                changed |= ToolRound::record_summary(
                    &mut round.summary_positions,
                    position,
                    item,
                    search_provider,
                    output,
                );
            }
        }
        Ok(changed)
    }

    pub(super) fn finish(
        self,
        round: &mut ToolRound,
        tools: &[Value],
        answer: &str,
    ) -> Result<(), &'static str> {
        if round.items.is_empty() {
            return Ok(());
        }
        let mut ids = HashSet::new();
        for item in &round.items {
            let id = item["call_id"].as_str().unwrap_or_default();
            let arguments = item["arguments"].as_str().unwrap_or_default();
            if id.is_empty()
                || !ids.insert(id)
                || !declared(tools, item)
                || serde_json::from_str::<Value>(arguments).is_err()
            {
                return Err("モデルが無効なツール呼び出しを返しました");
            }
        }
        if !answer.is_empty() || self.reasoning_content.is_some() {
            // Append so existing summary positions still point to their function calls.
            let mut message = json!({
                "type": "message", "role": "assistant",
                "content": [{ "type": "output_text", "text": answer }]
            });
            // Some thinking models require this field when continuing a tool call.
            if let Some(reasoning) = self.reasoning_content {
                message["reasoning_content"] = json!(reasoning);
            }
            round.items.push(message);
        }
        Ok(())
    }
}

fn declared(tools: &[Value], item: &Value) -> bool {
    tools
        .iter()
        .any(|tool| tool["type"] == "function" && tool["name"] == item["name"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_parallel_tool_outputs_and_attaches_media_after_all_results() {
        let body = request_body(
            "test-model",
            &[
                json!({"role": "user", "content": "Read two files"}),
                json!({"type": "reasoning", "encrypted_content": "responses-only"}),
                json!({"type": "function_call", "call_id": "image", "name": "file_read", "arguments": "{}"}),
                json!({"type": "function_call", "call_id": "text", "name": "file_read", "arguments": "{}"}),
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Reading"}]}),
                json!({"type": "function_call_output", "call_id": "image", "output": [
                    {"type": "input_image", "image_url": "data:image/png;base64,AAAA", "detail": "auto"}
                ]}),
                json!({"type": "function_call_output", "call_id": "text", "output": "File text"}),
            ],
            "Instructions",
            &[
                super::super::function_tool(false, "file_read", "Read", json!({"type": "object"})),
                json!({"type": "web_search"}),
            ],
            Some("high"),
            false,
        );
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 6);
        assert_eq!(
            messages[0],
            json!({"role": "system", "content": "Instructions"})
        );
        assert_eq!(messages[2]["content"], "Reading");
        assert_eq!(messages[2]["tool_calls"][0]["id"], "image");
        assert_eq!(messages[2]["tool_calls"][1]["id"], "text");
        assert_eq!(messages[3]["tool_call_id"], "image");
        assert_eq!(
            messages[4],
            json!({"role": "tool", "tool_call_id": "text", "content": "File text"})
        );
        assert_eq!(
            messages[5]["content"][0]["image_url"]["url"],
            "data:image/png;base64,AAAA"
        );
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert_eq!(body["tools"][0]["function"]["name"], "file_read");
        assert_eq!(body["reasoning_effort"], "high");
    }

    #[test]
    fn assembles_interleaved_calls_and_updates_the_original_summary() {
        let mut stream = Stream::default();
        let mut round = ToolRound::default();
        let mut output = TurnOutput::default();
        let tools = [
            json!({"type": "function", "name": "file_read"}),
            json!({"type": "function", "name": "get_model_info"}),
        ];
        let first = json!({"tool_calls": [
            {"index": 0, "id": "read", "function": {"name": "file_read", "arguments": "{\"path\":"}},
            {"index": 1, "id": "info", "function": {"name": "get_model_info", "arguments": "{}"}}
        ]});
        assert!(
            stream
                .observe(&first, &tools, &mut round, None, &mut output)
                .unwrap()
        );
        output.answer.push_str("続き");
        let last =
            json!({"tool_calls": [{"index": 0, "function": {"arguments": "\"note.txt\"}"}}]});
        assert!(
            stream
                .observe(&last, &tools, &mut round, None, &mut output)
                .unwrap()
        );
        stream.finish(&mut round, &tools, &output.answer).unwrap();
        let calls = round.calls(false);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].1["arguments"], "{\"path\":\"note.txt\"}");
        assert_eq!(calls[1].1["call_id"], "info");
        assert_eq!(output.tool_calls.len(), 2);
        assert_eq!(output.tool_calls[0].detail.as_deref(), Some("note.txt"));
        assert_eq!(output.tool_calls[0].offset, 0);
    }

    #[test]
    fn replays_reasoning_content_with_the_tool_call() {
        let tools = [json!({"type": "function", "name": "get_model_info"})];
        for parts in [["モデル", "を確認"], ["", ""]] {
            let mut stream = Stream::default();
            let mut round = ToolRound::default();
            let mut output = TurnOutput::default();
            for part in parts {
                stream
                    .observe(
                        &json!({"reasoning_content": part}),
                        &tools,
                        &mut round,
                        None,
                        &mut output,
                    )
                    .unwrap();
            }
            stream
                .observe(
                    &json!({"tool_calls": [{
                        "index": 0, "id": "call_info",
                        "function": {"name": "get_model_info", "arguments": "{}"}
                    }]}),
                    &tools,
                    &mut round,
                    None,
                    &mut output,
                )
                .unwrap();
            assert!(output.answer.is_empty());
            stream.finish(&mut round, &tools, &output.answer).unwrap();

            let mut items = round.items;
            items.push(json!({
                "type": "function_call_output", "call_id": "call_info", "output": "{}"
            }));
            let body = request_body("test-model", &items, "", &tools, None, false);
            assert_eq!(
                body["messages"][0],
                json!({
                    "role": "assistant", "content": null, "reasoning_content": parts.concat(),
                    "tool_calls": [{
                        "type": "function", "id": "call_info",
                        "function": {"name": "get_model_info", "arguments": "{}"}
                    }]
                })
            );
            assert_eq!(body["messages"][1]["tool_call_id"], "call_info");
        }
    }

    #[test]
    fn replays_unindexed_calls_with_their_original_signatures() {
        let tools = [
            json!({"type": "function", "name": "file_read"}),
            json!({"type": "function", "name": "get_model_info"}),
        ];
        let mut stream = Stream::default();
        let mut round = ToolRound::default();
        let mut output = TurnOutput::default();
        let extra = json!({"google": {"thought_signature": "opaque-signature"}});
        for delta in [
            json!({"tool_calls": [
                {"id": "read", "function": {"name": "file_read", "arguments": "{\"path\":"}, "extra_content": extra},
                {"id": "info", "function": {"name": "get_model_info", "arguments": "{}"}}
            ]}),
            json!({"tool_calls": [{"id": "read", "function": {"arguments": "\"note.txt\"}"}}]}),
        ] {
            stream
                .observe(&delta, &tools, &mut round, None, &mut output)
                .unwrap();
        }
        stream.finish(&mut round, &tools, "").unwrap();
        let body = request_body("test-model", &round.items, "", &tools, None, false);
        assert_eq!(
            body["messages"][0]["tool_calls"],
            json!([
                {"id": "read", "type": "function", "function": {"name": "file_read", "arguments": "{\"path\":\"note.txt\"}"}, "extra_content": extra},
                {"id": "info", "type": "function", "function": {"name": "get_model_info", "arguments": "{}"}}
            ])
        );
    }
}
