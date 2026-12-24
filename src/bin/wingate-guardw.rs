//! The guard without a window, for the login task. Like `pythonw` for `python`.
#![windows_subsystem = "windows"]

fn main() {
    std::process::exit(wingate::guard::cli::main());
}
