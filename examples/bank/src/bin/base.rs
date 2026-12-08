//! The `base` command for the bank.

fn main() -> std::process::ExitCode {
    aprumo_cli::main(bank::DECLARATIONS, bank::catalog())
}
