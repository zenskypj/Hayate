mod bigint;
mod lexer;
mod parser;
mod runtime;
pub(crate) use runtime::dom::{ExtensionRequestFilter, RequestDecision};
mod value;

pub(crate) use runtime::{history, windows};
pub use runtime::{Limits, Realm, ScriptPage};
pub(crate) use runtime::{ParserResources, PointerClick};
pub use bigint::BigInt;
pub use value::{JsString, Symbol, Value};

pub fn check_script(source: &str) -> Result<(), Error> {
    if source.len() > Limits::default().source_bytes {
        return Err(Error::new(
            ErrorKind::Limit,
            "source exceeds the byte limit",
        ));
    }
    parser::parse(source).map(|_| ())
}

fn with_js_stack<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, run)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    Reference,
    Type,
    Range,
    Uri,
    Thrown,
    WasmCompile,
    WasmLink,
    WasmRuntime,
    Limit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub offset: Option<usize>,
    pub message: String,
}

impl Error {
    fn syntax(offset: usize, message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Syntax,
            offset: Some(offset),
            message: message.into(),
        }
    }

    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            offset: None,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self.kind {
            ErrorKind::Syntax => "SyntaxError",
            ErrorKind::Reference => "ReferenceError",
            ErrorKind::Type => "TypeError",
            ErrorKind::Range => "RangeError",
            ErrorKind::Uri => "URIError",
            ErrorKind::Thrown => "Uncaught",
            ErrorKind::WasmCompile => "CompileError",
            ErrorKind::WasmLink => "LinkError",
            ErrorKind::WasmRuntime => "RuntimeError",
            ErrorKind::Limit => "ExecutionLimit",
        };
        write!(f, "{name}")?;
        if let Some(offset) = self.offset {
            write!(f, " at byte {offset}")?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for Error {}
