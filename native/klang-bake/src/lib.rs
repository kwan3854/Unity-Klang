//! The editor tool of Unity-Klang. It runs on the machine of a developer, never in a player.
//!
//! The commands are library functions too, so that the gates in `klang-bench/tests` can make their
//! own test files.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod encode;
pub mod hrtf;

use std::fmt;

/// Why a command did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The arguments make no sense. The tool prints how to call it.
    Usage(String),
    /// The input cannot be used, or the output cannot be written.
    Failed(String),
    /// The command exists, this build cannot run it yet.
    NotImplemented,
}

impl Failure {
    /// Exit code of the process. Unity tells the cases apart by it.
    pub fn code(&self) -> u8 {
        match self {
            Self::Failed(_) => 1,
            Self::Usage(_) => 2,
            Self::NotImplemented => 3,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) | Self::Failed(message) => f.write_str(message),
            Self::NotImplemented => f.write_str("this build of klang-bake cannot do that yet"),
        }
    }
}

impl std::error::Error for Failure {}

/// Runs the command that `args` names. `args` starts behind the name of the program.
pub fn run(args: &[String]) -> Result<(), Failure> {
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.as_str(), rest),
        None => return Err(Failure::Usage("no command".to_owned())),
    };
    match command {
        "hrtf" => hrtf::run(rest),
        "encode" => encode::run(rest),
        "help" | "--help" | "-h" => {
            println!("{}", usage());
            Ok(())
        }
        "--version" => {
            println!("klang-bake {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => Err(Failure::Usage(format!("unknown command {other}"))),
    }
}

/// How to call the tool.
pub fn usage() -> String {
    format!(
        "Usage:\n  klang-bake {}\n  klang-bake {}\n  klang-bake --version",
        hrtf::USAGE,
        encode::USAGE
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(line: &str) -> Result<(), Failure> {
        let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        run(&args)
    }

    #[test]
    fn mistakes_get_the_usage_and_help_succeeds() {
        assert!(matches!(call(""), Err(Failure::Usage(_))));
        assert!(matches!(call("bake"), Err(Failure::Usage(_))));
        assert_eq!(call("help"), Ok(()));
        assert_eq!(call("--version"), Ok(()));
        assert!(usage().contains("klang-bake hrtf ") && usage().contains("klang-bake encode "));
    }

    #[test]
    fn unity_can_tell_the_failures_apart() {
        let all = [
            Failure::Failed(String::new()),
            Failure::Usage(String::new()),
            Failure::NotImplemented,
        ];
        assert_eq!(all.map(|failure| failure.code()), [1, 2, 3]);
    }
}
