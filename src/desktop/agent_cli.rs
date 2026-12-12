//! Text-mode CLI connections. Browser actions still pass through the sidebar's approval loop.

use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use super::agent_client::{Connection, ModelMessage, Provider, Stream};
use serde_json::{Value, json};

struct Cli {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<Value>,
    deadline: Instant,
    _directory: tempfile::TempDir,
}

impl Cli {
    fn start(connection: &Connection, arguments: &[&str], seconds: u64) -> Result<Self, String> {
        connection.validate()?;
        let directory =
            tempfile::tempdir().map_err(|_| "CLI の作業ディレクトリを作成できません。")?;
        let executable = if connection.options.executable.is_empty() {
            connection
                .provider
                .executable()
                .ok_or("CLI が指定されていません。")?
        } else {
            &connection.options.executable
        };
        let mut command = Command::new(executable);
        #[cfg(target_os = "linux")]
        if std::env::var_os("APPIMAGE").is_some() {
            for variable in super::agent_ui::APPIMAGE_ENV {
                command.env_remove(variable.to_str().expect("ASCII environment key"));
            }
        }
        command
            .current_dir(directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        if connection.provider == Provider::Codex {
            if arguments.first() == Some(&"app-server") {
                // Model discovery can use the CLI catalog without loading user hooks or servers.
                command.env("CODEX_HOME", directory.path());
            }
            command.args([
                "--disable",
                "shell_tool",
                "--disable",
                "plugins",
                "--disable",
                "multi_agent",
                "-c",
                "mcp_servers={}",
                "-c",
                "web_search=\"disabled\"",
            ]);
            if !connection.options.base.is_empty() {
                let base = serde_json::to_string(&connection.options.base)
                    .map_err(|_| "接続先が無効です。")?;
                command.args([
                    "-c",
                    "model_provider=\"hayate_custom\"",
                    "-c",
                    "model_providers.hayate_custom.name=\"Hayate endpoint\"",
                    "-c",
                    &format!("model_providers.hayate_custom.base_url={base}"),
                    "-c",
                    "model_providers.hayate_custom.wire_api=\"responses\"",
                    "-c",
                    "model_providers.hayate_custom.requires_openai_auth=false",
                ]);
                if !connection.options.key.is_empty() {
                    command
                        .args([
                            "-c",
                            "model_providers.hayate_custom.env_key=\"KAZE_CONNECTION_KEY\"",
                        ])
                        .env("KAZE_CONNECTION_KEY", connection.options.key.as_str());
                }
            } else if !connection.options.key.is_empty() {
                command.env("OPENAI_API_KEY", connection.options.key.as_str());
            }
        } else {
            command.args([
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--settings",
                r#"{"disableAllHooks":true}"#,
                "--no-session-persistence",
            ]);
            if !connection.options.base.is_empty() {
                command
                    .arg("--bare")
                    .env("ANTHROPIC_BASE_URL", &connection.options.base)
                    .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
                    .env_remove("ANTHROPIC_AUTH_TOKEN")
                    .env_remove("ANTHROPIC_API_KEY");
            }
            if !connection.options.key.is_empty() {
                command.env("ANTHROPIC_API_KEY", connection.options.key.as_str());
            }
        }
        command.args(arguments);
        let mut child = command.spawn().map_err(|_| {
            format!(
                "{} を起動できません。実行ファイルを確認してください。",
                connection.provider.name()
            )
        })?;
        let input = child.stdin.take();
        let stdout = child.stdout.take().expect("CLI stdout is piped");
        let (sender, output) = mpsc::sync_channel(16);
        let thread = std::thread::Builder::new()
            .name("hayate-cli-output".into())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    let Ok(size) = (&mut stdout)
                        .take(1024 * 1024 + 1)
                        .read_until(b'\n', &mut line)
                    else {
                        break;
                    };
                    if size == 0 || size > 1024 * 1024 {
                        break;
                    }
                    if let Ok(message) = serde_json::from_slice(&line)
                        && sender.send(message).is_err()
                    {
                        break;
                    }
                }
            });
        if thread.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("CLI の応答を監視できません。".into());
        }
        Ok(Self {
            child,
            input,
            output,
            deadline: Instant::now() + Duration::from_secs(seconds),
            _directory: directory,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.input
            .as_mut()
            .ok_or("CLI の入力が閉じています。")?
            .write_all(bytes)
            .map_err(|_| "CLI に送信できませんでした。".into())
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        self.write(format!("{message}\n").as_bytes())
    }

    fn receive(&self) -> Result<Value, String> {
        self.output
            .recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| {
                "CLI の応答が終了または時間切れになりました。認証と設定を確認してください。".into()
            })
    }

    fn next_event(&self, stream: &Stream) -> Result<Value, String> {
        while Instant::now() < self.deadline {
            stream.check()?;
            match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => return Ok(event),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        Err("CLI の応答が終了または時間切れになりました。".into())
    }

    fn until(&self, filter: impl Fn(&Value) -> bool) -> Result<Value, String> {
        loop {
            let value = self.receive()?;
            if filter(&value) {
                return Ok(value);
            }
        }
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) fn models(connection: &Connection) -> Result<Vec<String>, String> {
    if connection.provider == Provider::Codex {
        let mut cli = Cli::start(connection, &["app-server", "--listen", "stdio://"], 15)?;
        cli.send(json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"hayate-browser","title":"Hayate Browser","version":env!("CARGO_PKG_VERSION")}}}))?;
        if cli
            .until(|message| message["id"] == 1)?
            .get("error")
            .is_some()
        {
            return Err("Codex の初期化に失敗しました。".into());
        }
        cli.send(json!({"method":"initialized"}))?;
        cli.send(
            json!({"id":2,"method":"model/list","params":{"limit":100,"includeHidden":false}}),
        )?;
        let response = cli.until(|message| message["id"] == 2)?;
        return model_ids(&response["result"]["data"], "model");
    }
    let mut cli = Cli::start(
        connection,
        &[
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ],
        15,
    )?;
    cli.send(
        json!({"type":"control_request","request_id":"models","request":{"subtype":"initialize"}}),
    )?;
    let response = cli.until(|message| message["response"]["request_id"] == "models")?;
    model_ids(&response["response"]["response"]["models"], "value")
}

fn model_ids(entries: &Value, key: &str) -> Result<Vec<String>, String> {
    let models = entries
        .as_array()
        .ok_or("CLI がモデル一覧を返しませんでした。")?;
    Ok(models
        .iter()
        .filter_map(|entry| entry[key].as_str().or_else(|| entry["id"].as_str()))
        .map(str::to_owned)
        .collect())
}

pub(super) fn chat(
    connection: &Connection,
    model: &str,
    messages: &[Value],
    tools: &[Value],
    stream: &Stream,
) -> Result<ModelMessage, String> {
    if !model
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:[]".contains(&byte))
    {
        return Err("CLI 用のモデル ID に使えない文字が含まれています。".into());
    }
    // A CLI has no browser tool handles. It can return a proposal for Hayate to validate.
    let instruction = if tools.is_empty() {
        ""
    } else {
        "If a browser tool is needed, return a single JSON object with content (string) and tool_calls (array of at most one object with id, type=function, and function containing name and arguments as a JSON-encoded string). Otherwise reply with plain text."
    };
    let prompt = json!({"instruction":instruction,"messages":messages,"browser_tools":tools});
    let mut cli = if connection.provider == Provider::Codex {
        Cli::start(
            connection,
            &[
                "--ask-for-approval",
                "never",
                "exec",
                "--ignore-user-config",
                "--ignore-rules",
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--ephemeral",
                "--json",
                "--model",
                model,
                "-",
            ],
            100,
        )?
    } else {
        Cli::start(
            connection,
            &[
                "--print",
                "--verbose",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--model",
                model,
            ],
            100,
        )?
    };
    let mut input = cli.input.take().ok_or("CLI の入力が閉じています。")?;
    std::thread::Builder::new()
        .name("hayate-cli-input".into())
        .spawn(move || {
            let _ = input.write_all(prompt.to_string().as_bytes());
        })
        .map_err(|_| "CLI に送信できませんでした。")?;
    let text = if connection.provider == Provider::Codex {
        let mut text = String::new();
        loop {
            let event = cli.next_event(stream)?;
            match event["type"].as_str() {
                Some("item.updated" | "item.completed")
                    if event["item"]["type"] == "agent_message" =>
                {
                    if let Some(message) = event["item"]["text"].as_str() {
                        if tools.is_empty()
                            && let Some(delta) = message.strip_prefix(&text)
                        {
                            stream.push(delta);
                        }
                        text = message.to_owned();
                    }
                }
                Some("turn.completed") => break text,
                Some("turn.failed" | "error") => {
                    return Err(
                        "Codex の応答が失敗しました。認証と接続先を確認してください。".into(),
                    );
                }
                _ => {}
            }
        }
    } else {
        let event = loop {
            let event = cli.next_event(stream)?;
            if event["type"] == "result" {
                break event;
            }
            if tools.is_empty()
                && event["type"] == "stream_event"
                && event["event"]["type"] == "content_block_delta"
                && let Some(text) = event["event"]["delta"]["text"].as_str()
            {
                stream.push(text);
            }
        };
        if event["is_error"] == true {
            return Err(
                "Claude Code の応答が失敗しました。認証と接続先を確認してください。".into(),
            );
        }
        event["result"].as_str().unwrap_or_default().to_owned()
    };
    if !tools.is_empty()
        && let Ok(proposal) = serde_json::from_str::<ModelMessage>(&text)
    {
        return Ok(proposal);
    }
    Ok(ModelMessage {
        content: Some(text),
        tool_calls: None,
        reasoning_content: None,
    })
}
