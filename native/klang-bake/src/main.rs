//! See [`klang_bake::usage`].

use klang_bake::{Failure, run, usage};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Err(failure) = run(&args) else {
        return ExitCode::SUCCESS;
    };
    eprintln!("klang-bake: {failure}");
    if matches!(failure, Failure::Usage(_)) {
        eprintln!("{}", usage());
    }
    ExitCode::from(failure.code())
}
