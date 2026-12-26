//! `yard`: the command line for Switchyard Core, and the hook and credential entry points that
//! agents call. Everything here is synchronous and bounded by deadlines.

pub mod askpass;
pub mod client;
pub mod commands;
pub mod connect;
pub mod hook;
pub mod install;
pub mod paths;
pub mod plan;
pub mod proc;
pub mod rdp;
pub mod rdp_open;
pub mod run;
pub mod secret_input;
pub mod servers;
pub mod statusline;
pub mod tools;

/// Entry point shared by the `yard` binary and the Runner (which runs as `yard` when invoked
/// through a symlink of that name, so remote hosts need only one installed binary).
pub fn cli_main() -> ! {
    use clap::Parser;
    use std::io::Write;
    let cli = commands::Cli::parse();
    let mut stdout = std::io::stdout().lock();
    let result = commands::run(cli, &mut stdout);
    let _ = stdout.flush();
    if let Err(failure) = result {
        eprintln!("yard: {}", failure.message);
        std::process::exit(failure.code);
    }
    std::process::exit(0)
}
