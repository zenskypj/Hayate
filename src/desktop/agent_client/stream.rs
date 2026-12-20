use std::{
    io::{BufRead, BufReader, Read},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{Function, ModelMessage, ToolCall, agent, function_type};
use serde_json::Value;

// One connection pool per answer. Shutting it down cannot interrupt login,
// model discovery or a subsequent answer.
pub(in crate::desktop) struct Stream {
    pub http: ureq::Agent,
    stopped: AtomicBool,
    preview: Mutex<String>,
}

impl Stream {
    pub fn new() -> Self {
        Self {
            http: agent(100),
            stopped: AtomicBool::new(false),
            preview: Mutex::default(),
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.http.clone().shutdown();
    }

    pub fn check(&self) -> Result<(), String> {
        if self.stopped.load(Ordering::Acquire) {
            Err(crate::ui!("停止しました。", "Stopped.").into())
        } else {
            Ok(())
        }
    }

    pub fn push(&self, delta: &str) {
        let mut buffer = self.preview.lock().unwrap();
        let limit = super::MAX_ANSWER * 4;
        if buffer.len() < limit {
            let end = delta.floor_char_boundary((limit - buffer.len()).min(delta.len()));
            buffer.push_str(&delta[..end]);
        }
    }

    pub fn take(&self) -> String {
        std::mem::take(&mut *self.preview.lock().unwrap())
    }
}

pub(super) fn read(
    body: impl Read,
    anthropic: bool,
    stream: &Stream,
) -> Result<ModelMessage, String> {
    let mut reader = BufReader::new(body.take(4 * 1024 * 1024));
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut tool: Option<ToolCall> = None;
    let mut finished = false;
    let mut tool_complete = false;
    let mut line = String::new();
    loop {
        stream.check()?;
        line.clear();
        if reader
            .read_line(&mut line)
            .map_err(|_| crate::ui!("応答が中断されました。", "Response interrupted."))?
            == 0
        {
            if finished {
                break;
            }
            return Err(crate::ui!("応答が途中で終了しました。", "Response ended early.").into());
        }
        // Some compatible servers accept stream=true but return a single JSON body.
        if line.trim_start().starts_with('{') {
            reader
                .read_to_string(&mut line)
                .map_err(|_| crate::ui!("応答が中断されました。", "Response interrupted."))?;
            let mut value: Value = serde_json::from_str(&line)
                .map_err(|_| crate::ui!("応答形式が無効です。", "Invalid response format."))?;
            return if anthropic {
                super::anthropic_message(value)
            } else {
                serde_json::from_value(value["choices"][0]["message"].take()).map_err(|_| {
                    crate::ui!("応答形式が無効です。", "Invalid response format.").into()
                })
            };
        }
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        if data.trim() == "[DONE]" && !anthropic {
            break;
        }
        let event: Value = serde_json::from_str(data.trim())
            .map_err(|_| crate::ui!("応答形式が無効です。", "Invalid response format."))?;
        if !event["error"].is_null() || event["type"] == "error" {
            return Err(crate::ui!(
                "モデルが応答中にエラーを返しました。",
                "The model returned an error while responding."
            )
            .into());
        }
        let part = if anthropic {
            match event["type"].as_str() {
                Some("message_stop") => break,
                Some("message_delta") => {
                    tool_complete = event["delta"]["stop_reason"] == "tool_use";
                    None
                }
                Some("content_block_start") => {
                    let block = &event["content_block"];
                    if block["type"] == "tool_use" {
                        if tool.is_some() {
                            return Err(crate::ui!(
                                "複数の操作は実行できません。",
                                "Only one action can run at a time."
                            )
                            .into());
                        }
                        tool = Some(ToolCall::new(&block["id"], &block["name"], String::new())?);
                    }
                    block["text"].as_str()
                }
                Some("content_block_delta") => {
                    let delta = &event["delta"];
                    if let Some(json) = delta["partial_json"].as_str() {
                        tool.as_mut()
                            .ok_or(crate::ui!("操作名がありません。", "Missing action name."))?
                            .function
                            .arguments
                            .push_str(json);
                    }
                    delta["text"].as_str()
                }
                _ => None,
            }
        } else {
            let choice = &event["choices"][0];
            if choice["index"].as_u64().unwrap_or(0) != 0 {
                continue;
            }
            let delta = &choice["delta"];
            if let Some(reason) = delta["reasoning_content"].as_str() {
                reasoning.push_str(reason);
            }
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                if call["index"].as_u64().unwrap_or(0) != 0
                    || call["type"].as_str().is_some_and(|t| t != "function")
                {
                    return Err(crate::ui!(
                        "操作の種類または件数が無効です。",
                        "Invalid action type or count."
                    )
                    .into());
                }
                let target = tool.get_or_insert_with(|| ToolCall {
                    id: String::new(),
                    kind: function_type(),
                    function: Function {
                        name: String::new(),
                        arguments: String::new(),
                    },
                });
                target.id.push_str(call["id"].as_str().unwrap_or_default());
                target
                    .function
                    .name
                    .push_str(call["function"]["name"].as_str().unwrap_or_default());
                target
                    .function
                    .arguments
                    .push_str(call["function"]["arguments"].as_str().unwrap_or_default());
            }
            if let Some(reason) = choice["finish_reason"].as_str() {
                finished = true;
                tool_complete = matches!(reason, "tool_calls" | "stop");
            }
            delta["content"].as_str()
        };
        if let Some(part) = part {
            text.push_str(part);
            stream.push(part);
        }
    }
    if tool.is_some() && !tool_complete {
        return Err(crate::ui!(
            "操作の応答が完了しませんでした。",
            "Action response incomplete."
        )
        .into());
    }
    if anthropic
        && let Some(call) = &mut tool
        && call.function.arguments.is_empty()
    {
        call.function.arguments.push_str("{}");
    }
    Ok(ModelMessage {
        content: Some(text),
        tool_calls: tool.map(|call| vec![call]),
        reasoning_content: (!reasoning.is_empty()).then_some(reasoning),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(events: &[Value]) -> String {
        events
            .iter()
            .map(|v| format!("data: {v}\r\n\r\n"))
            .collect()
    }

    #[test]
    fn chat_stream_keeps_reasoning_and_split_arguments_out_of_preview() {
        let stream = Stream::new();
        let mut input = events(&[
            json!({"choices":[{"delta":{"reasoning_content":"private"}}]}),
            json!({"choices":[{"delta":{"content":"見"}}]}),
            json!({"choices":[{"delta":{"content":"出し"}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"id","function":{"name":"read_page","arguments":"{"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]},"finish_reason":"tool_calls"}]}),
        ]);
        input.push_str("data: [DONE]\n\n");
        let message = read(input.as_bytes(), false, &stream).unwrap();
        assert_eq!(stream.take(), "見出し");
        assert_eq!(message.content.as_deref(), Some("見出し"));
        assert_eq!(message.reasoning_content.as_deref(), Some("private"));
        let call = message.single_call().unwrap().unwrap();
        assert_eq!(call.id, "id");
        assert_eq!(call.function.arguments, "{}");
    }

    #[test]
    fn anthropic_stream_decodes_text_and_tool_blocks() {
        let stream = Stream::new();
        let input = events(&[
            json!({"type":"content_block_delta","delta":{"text":"回答"}}),
            json!({"type":"content_block_start","content_block":{"type":"tool_use","id":"a","name":"read_page"}}),
            json!({"type":"content_block_delta","delta":{"partial_json":"{}"}}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
            json!({"type":"message_stop"}),
        ]);
        let message = read(input.as_bytes(), true, &stream).unwrap();
        assert_eq!(stream.take(), "回答");
        assert_eq!(
            message.single_call().unwrap().unwrap().function.arguments,
            "{}"
        );
    }

    #[test]
    fn incomplete_and_parallel_calls_are_rejected() {
        let stream = Stream::new();
        for index in [0, 1] {
            let input = events(&[
                json!({"choices":[{"delta":{"tool_calls":[{"index":index,"id":"a","function":{"name":"read_page","arguments":"{}"}}]}}]}),
                json!({"choices":[{"finish_reason":if index == 0 {"length"} else {"tool_calls"}}]}),
            ]);
            assert!(read(input.as_bytes(), false, &stream).is_err());
        }
        assert!(
            read(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n".as_slice(),
                false,
                &stream
            )
            .is_err()
        );
        assert_eq!(stream.take(), "a");
    }

    #[test]
    fn non_streaming_compatible_response_and_cancellation() {
        let stream = Stream::new();
        let input = br#"{"choices":[{"message":{"content":"final"}}]}"#;
        assert_eq!(
            read(input.as_slice(), false, &stream)
                .unwrap()
                .content
                .as_deref(),
            Some("final")
        );
        assert!(stream.take().is_empty());
        stream.stop();
        assert!(read(input.as_slice(), false, &stream).is_err());
    }
}
