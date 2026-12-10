//! Small process adapter for tools/check_js.py; one request creates one Realm.
use std::process::ExitCode;
use std::{
    io::{self, Read},
    path::PathBuf,
};

use hayate::js::{Error, ErrorKind, LocalModulePhase, Realm, check_module, check_script};
use serde::Deserialize;
use serde_json::{Value, json};

const INPUT_LIMIT: u64 = 16 * 1024 * 1024;
const HOST_PRINT: &str = "(function(log){Object.defineProperty(globalThis,'print',\
    {value:function(value){log(value)},writable:true,configurable:true,enumerable:false});})(console.log);";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    name: String,
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: String,
    #[serde(default)]
    harness: Vec<Script>,
    #[serde(default)]
    parse_only: bool,
    #[serde(default)]
    module_syntax: bool,
    #[serde(default)]
    module_path: Option<ModulePath>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModulePath {
    checkout: PathBuf,
    entry: PathBuf,
}

fn exception_type(kind: ErrorKind) -> Option<&'static str> {
    match kind {
        ErrorKind::Syntax => Some("SyntaxError"),
        ErrorKind::Reference => Some("ReferenceError"),
        ErrorKind::Type => Some("TypeError"),
        ErrorKind::Range => Some("RangeError"),
        ErrorKind::Uri => Some("URIError"),
        ErrorKind::WasmCompile => Some("CompileError"),
        ErrorKind::WasmLink => Some("LinkError"),
        ErrorKind::WasmRuntime => Some("RuntimeError"),
        ErrorKind::Limit => Some("ExecutionLimit"),
        // Public Error does not retain the original thrown Value. Its display
        // string cannot distinguish a constructor from a same-named string.
        ErrorKind::Thrown => None,
    }
}

fn failure(phase: &str, error: Error, output: Vec<String>, harness: Option<&str>) -> Value {
    json!({
        "protocol": 1,
        "phase": phase,
        "error_type": exception_type(error.kind),
        "message": error.to_string(),
        "output": output,
        "harness": harness,
    })
}

fn execute(request: Request) -> Value {
    let check = if request.module_syntax || request.module_path.is_some() {
        check_module
    } else {
        check_script
    };
    if let Err(error) = check(&request.source) {
        return failure("parse", error, Vec::new(), None);
    }
    if request.parse_only {
        return json!({"protocol": 1, "phase": "complete", "output": []});
    }
    let mut realm = Realm::default();
    if let Err(error) = realm.evaluate(HOST_PRINT) {
        return failure("host", error, realm.take_output(), None);
    }
    for script in request.harness {
        if let Err(error) = realm.evaluate(&script.source) {
            return failure("harness", error, realm.take_output(), Some(&script.name));
        }
    }
    // evaluate() also drains Promise jobs. Seeing a synchronous $DONE marker
    // does not stop evaluation or hide a subsequent job failure.
    if let Some(path) = request.module_path {
        return match realm.evaluate_local_module(&path.checkout, &path.entry, &request.source) {
            Ok(_) => json!({"protocol": 1, "phase": "complete", "output": realm.take_output()}),
            Err((phase, error)) => failure(
                match phase {
                    LocalModulePhase::Host => "host",
                    LocalModulePhase::Resolution => "resolution",
                    LocalModulePhase::Runtime => "runtime",
                },
                error,
                realm.take_output(),
                None,
            ),
        };
    }
    if request.module_syntax {
        let error = Error {
            kind: ErrorKind::Type,
            offset: None,
            message: "module execution requires a module_path".into(),
        };
        return failure("host", error, realm.take_output(), None);
    }
    match realm.evaluate(&request.source) {
        Ok(_) => json!({"protocol": 1, "phase": "complete", "output": realm.take_output()}),
        Err(error) => failure("runtime", error, realm.take_output(), None),
    }
}

fn read_request() -> Result<Request, String> {
    let mut input = Vec::new();
    io::stdin()
        .take(INPUT_LIMIT + 1)
        .read_to_end(&mut input)
        .map_err(|error| error.to_string())?;
    if input.len() as u64 > INPUT_LIMIT {
        return Err("adapter input exceeds 16 MiB".into());
    }
    serde_json::from_slice(&input).map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--capabilities"] {
        println!(
            "{}",
            json!({
                "protocol": 1,
                "name": "hayate-test262",
                "script": true,
                "module": true,
                "module_syntax": true,
                "host_bindings": ["print"],
                "async": "promise-jobs",
                "thrown_constructor": false,
            })
        );
        return ExitCode::SUCCESS;
    }
    if !args.is_empty() {
        eprintln!("usage: test262 [--capabilities]; otherwise read one JSON request from stdin");
        return ExitCode::from(2);
    }
    match read_request() {
        Ok(request) => {
            println!("{}", execute(request));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
