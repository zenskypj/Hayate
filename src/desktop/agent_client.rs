mod stream;
use std::time::Duration;
pub(super) use stream::Stream;
pub(super) const MAX_ANSWER: usize = 12_000;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use url::Url;

use super::agent_browser::{self, Access, BrowserTool};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Provider {
    Ollama,
    LmStudio,
    ChatGpt,
    Codex,
    ClaudeCode,
    OpenAi,
    OpenAiResponses,
    OpenRouter,
    OrcaRouter,
    Anthropic,
    Gemini,
    DeepSeek,
    Glm,
    Qwen,
    Mistral,
    Groq,
    Xai,
    Together,
    Fireworks,
    Compatible,
}

impl Provider {
    pub const ALL: &[Self] = &[
        Self::Ollama,
        Self::LmStudio,
        Self::ChatGpt,
        Self::Codex,
        Self::ClaudeCode,
        Self::OpenAiResponses,
        Self::OpenAi,
        Self::OpenRouter,
        Self::OrcaRouter,
        Self::Anthropic,
        Self::Gemini,
        Self::DeepSeek,
        Self::Glm,
        Self::Qwen,
        Self::Mistral,
        Self::Groq,
        Self::Xai,
        Self::Together,
        Self::Fireworks,
        Self::Compatible,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::ChatGpt => "ChatGPT (Subscription)",
            Self::Codex => "Codex CLI",
            Self::ClaudeCode => "Claude Code",
            Self::OpenAi => "OpenAI API (Chat Completions)",
            Self::OpenAiResponses => "OpenAI API (Responses)",
            Self::OpenRouter => "OpenRouter",
            Self::OrcaRouter => "OrcaRouter",
            Self::Anthropic => "Anthropic API",
            Self::Gemini => "Gemini",
            Self::DeepSeek => "DeepSeek",
            Self::Glm => "GLM (Z.ai)",
            Self::Qwen => "Qwen (DashScope)",
            Self::Mistral => "Mistral",
            Self::Groq => "Groq",
            Self::Xai => "xAI",
            Self::Together => "Together AI",
            Self::Fireworks => "Fireworks AI",
            Self::Compatible => crate::ui!("OpenAI 互換（任意）", "OpenAI-compatible (custom)"),
        }
    }

    pub fn endpoint(self) -> &'static str {
        match self {
            Self::Ollama => "http://127.0.0.1:11434",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::ChatGpt | Self::OpenAi | Self::OpenAiResponses => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::OrcaRouter => "https://api.orcarouter.ai/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Glm => "https://api.z.ai/api/paas/v4",
            Self::Qwen => "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
            Self::Mistral => "https://api.mistral.ai/v1",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::Xai => "https://api.x.ai/v1",
            Self::Together => "https://api.together.xyz/v1",
            Self::Fireworks => "https://api.fireworks.ai/inference/v1",
            Self::Codex | Self::ClaudeCode | Self::Compatible => "",
        }
    }

    pub fn executable(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some("codex"),
            Self::ClaudeCode => Some("claude"),
            _ => None,
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct ConnectionOptions {
    pub base: String,
    pub executable: String,
    #[serde(default)]
    pub manual_model: String,
    #[serde(default)]
    pub selected_model: String,
    #[serde(skip)]
    pub key: zeroize::Zeroizing<String>,
}

#[derive(Clone)]
pub(super) struct Connection {
    pub provider: Provider,
    pub options: ConnectionOptions,
    pub session: Option<super::agent_oauth::Session>,
}

impl Connection {
    pub fn validate(&self) -> Result<(), String> {
        if self.provider == Provider::ChatGpt {
            return Ok(());
        }
        if self.provider.executable().is_some()
            && (self.options.executable.chars().any(char::is_control)
                || self.options.executable.len() > 1024)
        {
            return Err(
                crate::ui!("実行ファイルのパスが無効です。", "Invalid executable path.").into(),
            );
        }
        if self.provider.executable().is_some() && self.options.base.is_empty() {
            return Ok(());
        }
        self.base().map(drop)
    }

    fn base(&self) -> Result<Url, String> {
        let base = if self.options.base.is_empty() {
            self.provider.endpoint()
        } else {
            &self.options.base
        };
        let url = Url::parse(base).map_err(|_| {
            crate::ui!(
                "API ベース URL を入力してください。",
                "Enter the API base URL."
            )
        })?;
        let loopback = match url.host() {
            Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if url.host().is_none()
            || !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(crate::ui!(
                "API ベース URL には HTTP または HTTPS の接続先を指定してください。",
                "Use an HTTP or HTTPS endpoint for the API base URL."
            )
            .into());
        }
        if url.scheme() == "http" && !loopback && !self.options.key.is_empty() {
            return Err(crate::ui!(
                "API キーを送信する接続先には HTTPS が必要です。",
                "Sending an API key requires HTTPS."
            )
            .into());
        }
        Ok(url)
    }

    fn endpoint(&self, resource: &str) -> Result<Url, String> {
        let mut base = self.base()?;
        if self.provider == Provider::LmStudio && base.path() == "/" {
            base.set_path("/v1");
        }
        base.path_segments_mut()
            .map_err(|_| crate::ui!("API ベース URL が無効です。", "Invalid API base URL."))?
            .pop_if_empty()
            .extend(resource.split('/'));
        Ok(base)
    }

    pub fn models(&self) -> Result<Vec<String>, String> {
        let mut ids: Vec<String> = if self.provider.executable().is_some() {
            super::agent_cli::models(self)?
        } else if self.provider == Provider::ChatGpt {
            self.session
                .as_ref()
                .ok_or(crate::ui!(
                    "先に ChatGPT にサインインしてください。",
                    "Sign in to ChatGPT first."
                ))?
                .models()?
        } else {
            self.model_entries()?
                .iter()
                .filter_map(|model| {
                    model
                        .get(if self.provider == Provider::Ollama {
                            "name"
                        } else {
                            "id"
                        })
                        .and_then(Value::as_str)
                        .map(|id| {
                            if self.provider == Provider::Gemini {
                                id.trim_start_matches("models/")
                            } else {
                                id
                            }
                        })
                        .map(str::to_owned)
                })
                .collect()
        };
        ids.retain(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control));
        ids.sort_unstable();
        ids.dedup();
        ids.truncate(512);
        Ok(ids)
    }

    fn model_entries(&self) -> Result<Vec<Value>, String> {
        let (path, key) = match self.provider {
            Provider::Ollama => ("api/tags", "models"),
            _ => ("models", "data"),
        };
        let mut url = self.endpoint(path)?;
        if self.provider == Provider::Anthropic {
            url.query_pairs_mut().append_pair("limit", "100");
        }
        let result = self.get_url(&agent(10), url)?;
        result
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .ok_or_else(|| {
                crate::ui!("モデル一覧の形式が無効です。", "Invalid model list format.").into()
            })
    }

    fn get_url(&self, agent: &ureq::Agent, url: Url) -> Result<Value, String> {
        let request = agent.get(url.as_str());
        let request = if self.provider == Provider::Anthropic {
            request.header("anthropic-version", "2023-06-01")
        } else {
            request
        };
        let request = if self.options.key.is_empty() {
            request
        } else if self.provider == Provider::Anthropic {
            request.header("x-api-key", self.options.key.as_str())
        } else {
            request.header("Authorization", format!("Bearer {}", *self.options.key))
        };
        decode(self.provider.name(), request.call())
    }

    fn post(&self, path: &str, body: &Value, timeout: u64) -> Result<Value, String> {
        decode(
            self.provider.name(),
            self.send_post(&agent(timeout), self.endpoint(path)?, body),
        )
    }

    fn send_post(
        &self,
        http: &ureq::Agent,
        endpoint: Url,
        body: &Value,
    ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        let request = http
            .post(endpoint.as_str())
            .header("Content-Type", "application/json");
        let request = if self.provider == Provider::Anthropic {
            request.header("anthropic-version", "2023-06-01")
        } else {
            request
        };
        let request = if self.options.key.is_empty() {
            request
        } else if self.provider == Provider::Anthropic {
            request.header("x-api-key", self.options.key.as_str())
        } else {
            request.header("Authorization", format!("Bearer {}", *self.options.key))
        };
        request.send(body.to_string().as_bytes())
    }

    fn completion(
        &self,
        path: &str,
        mut body: Value,
        stream: &Stream,
    ) -> Result<ModelMessage, String> {
        let name = self.provider.name();
        body["stream"] = json!(true);
        let mut response = self
            .send_post(&stream.http, self.endpoint(path)?, &body)
            .map_err(|_| {
                crate::ui_format!(
                    "{name} に接続できませんでした。",
                    "Could not connect to {name}."
                )
            })?;
        // Retry only an explicit rejection of the stream parameter, never a
        // network failure or a partially delivered answer.
        if matches!(response.status().as_u16(), 400 | 422) {
            let reason = response
                .body_mut()
                .with_config()
                .limit(16384)
                .read_to_string()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if reason.contains("stream")
                && [
                    "unsupported",
                    "not support",
                    "not allowed",
                    "unknown",
                    "unrecognized",
                    "false",
                ]
                .iter()
                .any(|word| reason.contains(word))
            {
                stream.check()?;
                body.as_object_mut().unwrap().remove("stream");
                response = self
                    .send_post(&stream.http, self.endpoint(path)?, &body)
                    .map_err(|_| {
                        crate::ui_format!(
                            "{name} に接続できませんでした。",
                            "Could not connect to {name}."
                        )
                    })?;
            }
        }
        if !response.status().is_success() {
            return Err(crate::ui_format!(
                "{name} が HTTP {} を返しました。",
                "{name} returned HTTP {}.",
                response.status().as_u16()
            ));
        }
        stream::read(
            response.body_mut().as_reader(),
            self.provider == Provider::Anthropic,
            stream,
        )
    }

    pub fn vision(&self, model: &str) -> bool {
        if self.provider.executable().is_some() {
            return false;
        }
        if self.provider == Provider::ChatGpt {
            return self
                .session
                .as_ref()
                .is_some_and(|session| session.vision(model));
        }
        if self.provider == Provider::Ollama {
            return self
                .post("api/show", &json!({"model":model}), 5)
                .is_ok_and(|entry| array_has(&entry["capabilities"], "vision"));
        }
        let entries = if self.provider == Provider::LmStudio {
            self.base().ok().and_then(|mut base| {
                let path = base
                    .path()
                    .trim_end_matches('/')
                    .trim_end_matches("/v1")
                    .to_owned();
                base.set_path(&format!("{path}/api/v1/models"));
                self.get_url(&agent(5), base)
                    .ok()?
                    .get("models")?
                    .as_array()
                    .cloned()
            })
        } else {
            self.model_entries().ok()
        };
        entries.is_some_and(|entries| {
            entries.iter().any(|entry| {
                let matches_id = ["id", "key"].iter().any(|key| {
                    entry[*key]
                        .as_str()
                        .is_some_and(|id| id.trim_start_matches("models/") == model)
                }) || entry["loaded_instances"].as_array().is_some_and(
                    |instances| instances.iter().any(|instance| instance["id"] == model),
                );
                matches_id && supports_vision(entry)
            })
        })
    }
    pub fn chat(
        &self,
        model: &str,
        messages: &[Value],
        access: Access,
        vision: bool,
        stream: &Stream,
    ) -> Result<Reply, String> {
        stream.check()?;
        let mut tools = Vec::new();
        if access.tabs {
            tools = vec![
                tool(
                    "open_tab",
                    "Open an HTTPS URL in a new tab immediately.",
                    &[("url", "string")],
                ),
                tool("close_tab", "Close the current task tab immediately.", &[]),
            ];
            if access.page {
                tools.extend([
                    tool("point_element","Show the user the target with a browser-only cursor without activating it. Use an ID from read_page.",&[("element","integer")]),
                    tool("click_element", "Click an element identified by the most recent page observation.", &[("element", "integer")]),
                    tool("fill_element", "Fill an ordinary editable field from the latest observation. Never ask for, enter, or infer passwords or payment data.", &[("element", "integer"), ("value", "string")]),
                    tool("scroll_page", "Scroll the task tab vertically, in CSS pixels. Positive is down.", &[("delta", "integer")]),
                ]);
            }
        }
        if access.page {
            tools.extend([
                tool("read_page", "Read rendered visible text and interactive element IDs in the current task tab. Read again after changes.", &[]),
                tool("find_page_text", "Count occurrences of a phrase in the current viewport, without scrolling or editing.", &[("text", "string")]),
                tool("page_outline", "Read the visible heading hierarchy of the shared document.", &[]),
            ]);
            if vision {
                tools.push(tool(
                    "capture_page",
                    "Capture the current visible viewport when rendered text is insufficient.",
                    &[],
                ));
            }
        }
        agent_browser::tools(access, &mut tools);
        let message = if self.provider.executable().is_some() {
            super::agent_cli::chat(self, model, messages, &tools, stream)?
        } else if self.provider == Provider::ChatGpt {
            self.session
                .as_ref()
                .ok_or(crate::ui!(
                    "先に ChatGPT にサインインしてください。",
                    "Sign in to ChatGPT first."
                ))?
                .chat(model, messages, &tools, stream)?
        } else if self.provider == Provider::OpenAiResponses {
            super::agent_oauth::responses(
                "OpenAI",
                self.endpoint("responses")?.as_str(),
                self.options.key.as_str(),
                model,
                messages,
                &tools,
                stream,
            )?
        } else if self.provider == Provider::Anthropic {
            let body = anthropic_request(model, messages, &tools);
            self.completion("messages", body, stream)?
        } else {
            let mut body = json!({ "model": model, "messages": messages });
            if !tools.is_empty() {
                body["tools"] = json!(tools);
            }
            let path = if self.provider == Provider::Ollama {
                "v1/chat/completions"
            } else {
                "chat/completions"
            };
            self.completion(path, body, stream)?
        };
        let tool = if tools.is_empty() {
            None
        } else {
            message.single_call()?
        };
        let call = tool
            .map(|call| {
                let action = call.function.proposal()?;
                if !action.permitted(access, vision) {
                    return Err(crate::ui!(
                        "この操作に必要な共有・操作設定が有効になっていません。",
                        "Enable the required sharing and action permissions first."
                    )
                    .into());
                }
                Ok::<_, String>((call, action))
            })
            .transpose()?;
        let text = message
            .content
            .unwrap_or_default()
            .trim()
            .chars()
            .take(MAX_ANSWER)
            .collect::<String>();
        if text.is_empty() && call.is_none() {
            return Err(crate::ui!(
                "モデルが表示できる応答を返しませんでした。",
                "The model returned no displayable response."
            )
            .into());
        }
        let reasoning = message
            .reasoning_content
            .filter(|text| text.len() <= 128 * 1024);
        Ok(Reply {
            text,
            call,
            vision,
            reasoning,
        })
    }
}

pub(super) fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .into()
}

pub(super) fn decode<T: DeserializeOwned>(
    name: &str,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T, String> {
    let mut response = response.map_err(|_| {
        crate::ui_format!(
            "{name} に接続できないか、応答が時間切れになりました。",
            "Could not connect to {name} or the response timed out."
        )
    })?;
    if !response.status().is_success() {
        return Err(crate::ui_format!(
            "{name} が HTTP {} を返しました。",
            "{name} returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| {
            crate::ui_format!(
                "{name} の応答を読み込めませんでした。",
                "Could not read the response from {name}."
            )
        })?;
    serde_json::from_slice(&bytes).map_err(|_| {
        crate::ui_format!(
            "{name} の応答形式を読み取れませんでした。",
            "Could not parse the response from {name}."
        )
    })
}

fn array_has(value: &Value, kind: &str) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item == kind))
}

pub(super) fn supports_vision(entry: &Value) -> bool {
    entry["vision"] == true
        || entry.pointer("/capabilities/vision") == Some(&Value::Bool(true))
        || entry.pointer("/capabilities/image_input/supported") == Some(&Value::Bool(true))
        || array_has(&entry["input_modalities"], "image")
        || array_has(&entry["inputModalities"], "image")
        || array_has(&entry["architecture"]["input_modalities"], "image")
        || array_has(&entry["modalities"]["input"], "image")
}

fn anthropic_request(model: &str, messages: &[Value], tools: &[Value]) -> Value {
    let mut system = Vec::new();
    let mut history = Vec::new();
    for message in messages {
        let role = message["role"].as_str().unwrap_or_default();
        if role == "system" {
            system.extend(message["content"].as_str());
            continue;
        }
        let mut blocks = Vec::new();
        if role == "tool" {
            blocks.push(json!({"type":"tool_result","tool_use_id":message["tool_call_id"],"content":message["content"]}));
        } else {
            if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
                blocks.push(json!({"type":"text","text":text}));
            }
            for part in message["content"].as_array().into_iter().flatten() {
                if let Some(text) = part["text"].as_str() {
                    blocks.push(json!({"type":"text","text":text}));
                }
                if let Some(image) = part["image_url"]["url"]
                    .as_str()
                    .and_then(|url| url.strip_prefix("data:image/png;base64,"))
                {
                    blocks.push(json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":image}}));
                }
            }
            for call in message["tool_calls"].as_array().into_iter().flatten() {
                let input: Value =
                    serde_json::from_str(call["function"]["arguments"].as_str().unwrap_or("{}"))
                        .unwrap_or_else(|_| json!({}));
                blocks.push(json!({"type":"tool_use","id":call["id"],"name":call["function"]["name"],"input":input}));
            }
        }
        if !blocks.is_empty() {
            history.push(json!({"role":if role == "assistant" { "assistant" } else { "user" },"content":blocks}));
        }
    }
    let mut body = json!({"model":model,"messages":history,"max_tokens":4096});
    if !system.is_empty() {
        body["system"] = json!(system.join("\n"));
    }
    if !tools.is_empty() {
        body["tools"] =
            json!(tools.iter().map(|tool| json!({
            "name":tool["function"]["name"],"description":tool["function"]["description"],
            "input_schema":tool["function"]["parameters"]
        })).collect::<Vec<_>>());
        body["tool_choice"] = json!({"type":"auto","disable_parallel_tool_use":true});
    }
    body
}

fn anthropic_message(response: Value) -> Result<ModelMessage, String> {
    let blocks = response["content"].as_array().ok_or(crate::ui!(
        "Claude の応答形式が無効です。",
        "Invalid Claude response format."
    ))?;
    let mut text = Vec::new();
    let mut calls = Vec::new();
    for block in blocks {
        match block["type"].as_str() {
            Some("text") => text.extend(block["text"].as_str()),
            Some("tool_use") => calls.push(ToolCall::new(
                &block["id"],
                &block["name"],
                block["input"].to_string(),
            )?),
            _ => {}
        }
    }
    Ok(ModelMessage {
        content: Some(text.join("\n")),
        tool_calls: Some(calls),
        reasoning_content: None,
    })
}

pub(super) fn tool(name: &str, description: &str, params: &[(&str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = params
        .iter()
        .map(|(name, kind)| ((*name).into(), json!({ "type": kind })))
        .collect();
    json!({ "type": "function", "function": { "name": name, "description": description,
        "parameters": { "type": "object", "properties": properties,
            "required": params.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            "additionalProperties": false } } })
}

pub(super) struct Reply {
    pub text: String,
    pub call: Option<(ToolCall, Action)>,
    pub vision: bool,
    pub reasoning: Option<String>,
}

#[derive(Clone)]
pub(super) enum Action {
    Open(Url),
    Close,
    Read,
    Find(String),
    Outline,
    Point(u32),
    Click(u32),
    Fill(u32, String),
    Scroll(i32),
    Capture,
    Browser(BrowserTool),
}

impl Action {
    fn permitted(&self, access: Access, vision: bool) -> bool {
        match self {
            Self::Open(_) | Self::Close => access.tabs,
            Self::Read | Self::Find(_) | Self::Outline => access.page,
            Self::Capture => access.page && vision,
            Self::Point(_) | Self::Click(_) | Self::Fill(_, _) | Self::Scroll(_) => {
                access.page && access.tabs
            }
            Self::Browser(tool) => tool.permitted(access),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ModelMessage {
    pub content: Option<String>,
    pub tool_calls: Option<Vec<ToolCall>>,
    pub reasoning_content: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default = "function_type")]
    kind: String,
    function: Function,
}

impl ToolCall {
    pub fn new(id: &Value, name: &Value, arguments: String) -> Result<Self, String> {
        Ok(Self {
            id: id
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or(crate::ui!("操作の ID がありません。", "Missing action ID."))?
                .into(),
            kind: function_type(),
            function: Function {
                name: name
                    .as_str()
                    .ok_or(crate::ui!("操作名がありません。", "Missing action name."))?
                    .into(),
                arguments,
            },
        })
    }
}

fn function_type() -> String {
    "function".into()
}

#[derive(Clone, Serialize, Deserialize)]
struct Function {
    name: String,
    arguments: String,
}

impl ModelMessage {
    fn single_call(&self) -> Result<Option<ToolCall>, String> {
        match self.tool_calls.as_deref().unwrap_or_default() {
            [] => Ok(None),
            [call] if call.kind == "function" && call.id.len() <= 256 => Ok(Some(call.clone())),
            _ => Err(crate::ui!(
                "モデルは１回の応答につき１件の操作を返す必要があります。",
                "The model must return one action per response."
            )
            .into()),
        }
    }
}

impl Function {
    fn proposal(&self) -> Result<Action, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Open {
            url: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Empty {}
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FindText {
            text: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Click {
            element: u32,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fill {
            element: u32,
            value: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Scroll {
            delta: i32,
        }

        if self.arguments.len() <= 4096 {
            match self.name.as_str() {
                "open_tab" => {
                    if let Ok(args) = serde_json::from_str::<Open>(&self.arguments)
                        && let Ok(url) = Url::parse(&args.url)
                        && url.scheme() == "https"
                        && url.host().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                    {
                        return Ok(Action::Open(url));
                    }
                }
                "close_tab" | "read_page" | "capture_page" | "page_outline"
                    if serde_json::from_str::<Empty>(&self.arguments).is_ok() =>
                {
                    return Ok(match self.name.as_str() {
                        "close_tab" => Action::Close,
                        "read_page" => Action::Read,
                        "page_outline" => Action::Outline,
                        _ => Action::Capture,
                    });
                }
                "find_page_text" => {
                    if let Ok(args) = serde_json::from_str::<FindText>(&self.arguments)
                        && !args.text.trim().is_empty()
                        && args.text.chars().count() <= 160
                        && !args.text.chars().any(char::is_control)
                    {
                        return Ok(Action::Find(args.text.trim().to_owned()));
                    }
                }
                "click_element" | "point_element" => {
                    if let Ok(args) = serde_json::from_str::<Click>(&self.arguments)
                        && args.element > 0
                    {
                        return Ok(if self.name == "point_element" {
                            Action::Point(args.element)
                        } else {
                            Action::Click(args.element)
                        });
                    }
                }
                "fill_element" => {
                    if let Ok(args) = serde_json::from_str::<Fill>(&self.arguments)
                        && args.element > 0
                        && args.value.len() <= 2048
                        && !args.value.contains('\0')
                    {
                        return Ok(Action::Fill(args.element, args.value));
                    }
                }
                "scroll_page" => {
                    if let Ok(args) = serde_json::from_str::<Scroll>(&self.arguments)
                        && matches!(args.delta, -1600..=-1 | 1..=1600)
                    {
                        return Ok(Action::Scroll(args.delta));
                    }
                }
                _ => {}
            }
        }
        if self.arguments.len() <= 4096
            && let Some(tool) = BrowserTool::parse(&self.name, &self.arguments)
        {
            return Ok(Action::Browser(tool));
        }
        Err(crate::ui!(
            "モデルが無効なタブ操作を提案しました。",
            "The model proposed an invalid tab action."
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_bases_keep_their_path_and_keys_require_a_private_transport() {
        let mut connection = Connection {
            provider: Provider::Compatible,
            options: ConnectionOptions {
                base: "https://example.test/gateway/v2/".into(),
                key: zeroize::Zeroizing::new("test-only".into()),
                ..ConnectionOptions::default()
            },
            session: None,
        };
        assert_eq!(
            connection.endpoint("chat/completions").unwrap().as_str(),
            "https://example.test/gateway/v2/chat/completions"
        );
        connection.options.base = "http://192.0.2.5/v1".into();
        assert!(connection.validate().is_err());
        connection.options.base = "http://127.0.0.1:1234/v1".into();
        assert!(connection.validate().is_ok());
    }

    #[test]
    fn anthropic_history_round_trips_tools_and_images() {
        let body = anthropic_request(
            "fixture",
            &[
                json!({"role":"system","content":"instructions"}),
                json!({"role":"assistant","tool_calls":[{"id":"toolu_1","function":{"name":"read_page","arguments":"{}"}}]}),
                json!({"role":"tool","tool_call_id":"toolu_1","content":"result"}),
                json!({"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,AAA"}}]}),
            ],
            &[],
        );
        assert_eq!(body["system"], "instructions");
        assert_eq!(body["messages"][0]["content"][0]["id"], "toolu_1");
        assert_eq!(body["messages"][1]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(body["messages"][2]["content"][0]["source"]["data"], "AAA");
        let message = anthropic_message(
            json!({"content":[{"type":"tool_use","id":"toolu_1","name":"read_page","input":{}}]}),
        )
        .unwrap();
        assert!(matches!(
            message.single_call().unwrap().unwrap().function.proposal(),
            Ok(Action::Read)
        ));
    }

    #[test]
    fn proposal_accepts_an_https_tab_and_rejects_credentials_and_browser_commands() {
        for (url, valid) in [
            ("https://example.test/query?q=one", true),
            ("https://name:secret@example.test/", false),
            ("hayate:settings", false),
            ("file:///tmp/private", false),
            ("javascript:alert(1)", false),
        ] {
            let function = Function {
                name: "open_tab".into(),
                arguments: json!({ "url": url }).to_string(),
            };
            assert_eq!(function.proposal().is_ok(), valid);
        }
    }
}

#[cfg(test)]
#[test]
fn reading_shared_pages_does_not_grant_control_or_allow_unshared_reads() {
    let find = Function {
        name: "find_page_text".into(),
        arguments: r#"{"text":"  example  "}"#.into(),
    }
    .proposal()
    .unwrap();
    assert!(matches!(&find, Action::Find(query) if query == "example"));
    let shared = Access {
        page: true,
        ..Default::default()
    };
    let control = Access {
        tabs: true,
        ..Default::default()
    };
    for action in [Action::Read, Action::Outline, find] {
        assert!(action.permitted(shared, false));
        assert!(!action.permitted(control, true));
    }
    assert!(!Action::Click(1).permitted(shared, true));
    assert!(!Action::Capture.permitted(shared, false));
    assert!(Action::Capture.permitted(shared, true));
    assert!(!Action::Close.permitted(shared, true));
}
