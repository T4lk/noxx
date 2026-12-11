// No console window, in test (debug) builds too; logs: RUST_LOG + a terminal run.
#![windows_subsystem = "windows"]

fn main() {
    noxx::run();
}
