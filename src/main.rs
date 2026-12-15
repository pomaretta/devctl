#![allow(non_snake_case, non_upper_case_globals, dead_code, unused_imports, unused_variables)]
#[macro_use]
mod util;
mod cli;
mod cmds;
mod core;
mod mcp;
mod procs;
mod report;
mod rules;
mod update;

fn main() {
    cli::main();
}
