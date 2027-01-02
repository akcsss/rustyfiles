//! rustyfiles-installer.exe: a small file that stays the same from release to release. It fetches the current Setup from GitHub, checks
//! that it was signed with our key, and runs it; the window only shows how far it is. `--silent` does the same without a window and
//! passes the word on to the Setup.
//!
//! Why it exists: each release's Setup is a new file, and SmartScreen and antivirus engines judge a new unsigned file from nothing every
//! time. This one is judged once. The big Setup stays beside it, for PCs without a line.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let silent = std::env::args().skip(1).any(|a| a == "--silent" || a == "-s");
    ui::run(silent)
}

#[cfg(not(windows))]
fn main() {}
