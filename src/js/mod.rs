mod bigint;
pub(crate) mod input;
mod lexer;
mod parser;
mod runtime;

/// Flattens SVG path data for CSS shapes.
pub(crate) fn path_polygons(text: &str) -> Option<Vec<Vec<[f64; 2]>>> {
    runtime::path_polygons(text)
}
pub(crate) use runtime::dom::{ExtensionRequestFilter, RequestDecision};
mod value;

pub use bigint::BigInt;
pub(crate) use runtime::{
    EnterKey, KeyboardInput, NavigationTiming, ParserResources, PointerClick, ScriptDownload,
    VisualViewport,
};
pub use runtime::{Limits, LocalModulePhase, Realm, ScriptPage};
pub(crate) use runtime::{history, windows};
pub use value::{JsString, Symbol, Value};

pub fn check_script(source: &str) -> Result<(), Error> {
    check_source_size(source)?;
    parser::parse(source).map(|_| ())
}

/// Check the syntax of an ECMAScript module without loading its imports.
pub fn check_module(source: &str) -> Result<(), Error> {
    check_source_size(source)?;
    parser::modules::parse(source).map(|_| ())
}

fn check_source_size(source: &str) -> Result<(), Error> {
    if source.len() > Limits::default().source_bytes {
        return Err(Error::new(
            ErrorKind::Limit,
            "source exceeds the byte limit",
        ));
    }
    Ok(())
}

fn with_js_stack<T>(run: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "android")]
    if crate::android::on_thread_stack() {
        return run();
    }
    // Native calls between two checks can compile a nested regular expression.
    stacker::maybe_grow(256 * 1024, 2 * 1024 * 1024, run)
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
    /// Identity-checked built-in or harness constructor for an uncaught value.
    pub thrown_constructor: Option<&'static str>,
}

impl Error {
    fn syntax(offset: usize, message: impl Into<String>) -> Self {
        Self {
            kind: ErrorKind::Syntax,
            offset: Some(offset),
            message: message.into(),
            thrown_constructor: None,
        }
    }

    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let message = message.into();
        if crate::diagnostics::enabled() {
            match kind {
                ErrorKind::Reference => {
                    if let Some(name) = message.strip_suffix(" is not defined") {
                        crate::diagnostics::record("js-global", name);
                    }
                }
                ErrorKind::Type => {
                    if let Some(rest) = message.strip_prefix("property or binding \"")
                        && let Some((name, _)) = rest.split_once("\" is not callable")
                    {
                        crate::diagnostics::record("js-method", name);
                    }
                }
                _ => (),
            }
        }
        Self {
            kind,
            offset: None,
            message,
            thrown_constructor: None,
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
