//! Changes Granny files from the command line.

mod args;
mod batch;
mod bundle;
mod check;
mod commands;
mod exchange;
mod info;
mod job;
mod look;
mod picture;
mod shape;
mod store;
mod strings;
mod tidy;
mod tracks;

use std::process::ExitCode;

use args::Args;
use commands::Run;

type Outcome<T = ()> = Result<T, String>;

/// Something that isn't right, but doesn't stop the work.
fn warn(what: impl AsRef<str>) {
    eprintln!("warning: {}", what.as_ref());
}

fn main() -> ExitCode {
    let mut words = std::env::args().skip(1).peekable();
    let Some(name) = words.next() else {
        print!("{}", commands::overview());
        return ExitCode::from(2);
    };
    match name.trim_start_matches('-') {
        "help" | "h" => {
            let Some(name) = words.next() else {
                print!("{}", commands::overview());
                return ExitCode::SUCCESS;
            };
            let Some(command) = commands::named(&name) else {
                return misused(&format!("there is no command {name}"), "help");
            };
            print!("{}", command.help());
            return ExitCode::SUCCESS;
        }
        "version" | "V" => {
            println!("Trove-RIG {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let Some(command) = commands::named(&name) else {
        return misused(&format!("there is no command {name}"), "help");
    };
    let words: Vec<String> = words.collect();
    if words.iter().any(|word| word == "--help" || word == "-h") {
        print!("{}", command.help());
        return ExitCode::SUCCESS;
    }
    let help = format!("help {}", command.name);
    let args = match Args::read(command, words) {
        Ok(args) => args,
        Err(problem) => return misused(&problem, &help),
    };
    let done = match command.run {
        Run::Step(step) => job::run_step(step, &args),
        Run::Whole(run) => run(&args),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("error: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn misused(problem: &str, help: &str) -> ExitCode {
    eprintln!("error: {problem}\nSee: trove-rig-cli {help}");
    ExitCode::from(2)
}
