//! `yard`: the command line for Switchyard Core, and the hook and credential entry points that
//! agents call. Everything here is synchronous and bounded by deadlines.

pub mod askpass;
pub mod client;
pub mod commands;
pub mod connect;
pub mod conversation;
pub mod hook;
pub mod install;
pub mod opencode;
pub mod paths;
pub mod plan;
pub mod proc;
pub mod query;
pub mod rdp;
pub mod rdp_open;
pub mod routine;
pub mod run;
pub mod secret_input;
pub mod servers;
pub mod statusline;
pub mod telemetry;
pub mod tools;

/// Entry point shared by the `yard` binary and the Runner (which runs as `yard` when invoked
/// through a symlink of that name, so remote hosts need only one installed binary).
pub fn cli_main() -> ! {
    use clap::Parser;
    use std::io::Write;
    // `ssh` starts its password helper as `yard <question>`: no command line of ours, so this
    // comes before the arguments are read.
    if std::env::var_os(askpass::VARIABLE).is_some_and(|v| !v.is_empty()) {
        let mut args = std::env::args_os().skip(1);
        if let (Some(prompt), None) = (args.next(), args.next()) {
            std::process::exit(askpass::run(&prompt.to_string_lossy()));
        }
    }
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
