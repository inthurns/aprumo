//! The `base` command for aprumo projects.
//!
//! No subcommands exist yet; `new`, `check`, `explain` and `fix` are planned.

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("base: no commands available yet");
    ExitCode::FAILURE
}
