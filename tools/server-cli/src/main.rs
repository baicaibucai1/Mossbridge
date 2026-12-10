mod accounts;
mod args;
mod builder;
mod pack;
mod serve;

use anyhow::Result;
use args::Command;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    match args::parse(std::env::args().skip(1))? {
        Command::Build(options) => builder::build(&options),
        Command::Pack(options) => pack::build(&options),
        Command::Inspect(root, json) => builder::inspect(&root, json),
        Command::Serve(options) => serve::serve(&options),
        Command::Help => {
            print!("{}", args::help());
            Ok(())
        }
        Command::Version => {
            println!("mossbridge-server {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}
