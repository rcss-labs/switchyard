use clap::Parser;
use std::io::Write;
use yard::commands::{run, Cli};

fn main() {
    let cli = Cli::parse();
    let mut stdout = std::io::stdout().lock();
    let result = run(cli, &mut stdout);
    let _ = stdout.flush();
    if let Err(failure) = result {
        eprintln!("yard: {}", failure.message);
        std::process::exit(failure.code);
    }
}
