//! The `undone` command. Everything it can do lives in `cli`; the engine
//! itself is the library (`lib.rs`).

mod cli;

fn main() -> std::process::ExitCode {
    cli::main()
}
