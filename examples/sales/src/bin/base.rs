//! The `base` command for the sales example.

fn main() -> std::process::ExitCode {
    aprumo_cli::main(sales::DECLARATIONS, sales::catalog())
}
