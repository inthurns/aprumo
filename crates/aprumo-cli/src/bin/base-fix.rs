//! `base-fix [--src <dir>]`: `base fix` without the app.
//!
//! A stale `triggers` stops the app from compiling, and with it the app's
//! own `base` binary; this one reads only the sources.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = match args.as_slice() {
        [] => "src",
        [flag, dir] if flag == "--src" => dir.as_str(),
        _ => {
            eprintln!("usage: base-fix [--src <dir>]");
            return ExitCode::from(2);
        }
    };
    let (code, out, err) = aprumo_cli::fix::run(dir);
    print!("{out}");
    eprint!("{err}");
    code
}
