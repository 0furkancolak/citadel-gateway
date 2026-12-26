//! Talks to the running gateway with console events and through its config file.

use std::io;
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;

/// Without a group of its own, an event for the gateway would also stop the tests.
pub fn prepare(command: &mut Command) {
    command.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

/// There is no signal for a reload, so every test gateway watches its config.
pub fn reloadable(toml: &str) -> String {
    if toml.contains("watch_config") { toml.to_owned() } else { format!("watch_config = true\n{toml}") }
}

/// Windows can send Ctrl+Break to one process group, but Ctrl+C only to a whole console.
pub fn terminate(process: u32) {
    // SAFETY: the call takes two numbers and touches no memory of this process.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, process) };
    assert_ne!(sent, 0, "{}", io::Error::last_os_error());
}

/// The changed file is the request.
pub fn ask_for_reload(_process: u32) {}
