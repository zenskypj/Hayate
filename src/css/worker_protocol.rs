use std::io::{self, BufWriter, Read, Write};

use super::tokenizer::Tokenizer;

/// Tokenize a complete stylesheet after the worker has entered its OS sandbox.
pub fn run_stylesheet_worker(mut input: impl Read, output: impl Write) -> io::Result<()> {
    let mut source = String::new();
    input.read_to_string(&mut source)?;
    let mut output = BufWriter::new(output);
    for token in Tokenizer::new(&source) {
        serde_json::to_writer(&mut output, &token)?;
        output.write_all(b"\n")?;
    }
    output.flush()
}
