//! `yard`: the command line for Switchyard Core, and the hook and credential entry points that
//! agents call. Everything here is synchronous and bounded by deadlines.

pub mod client;
pub mod commands;
pub mod hook;
pub mod paths;
