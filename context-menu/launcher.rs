#![windows_subsystem = "windows"]
mod location;

// Do not accept executable names or arbitrary arguments from activation.
fn main() {
    if let Some(launcher) = location::launcher() {
        let _ = std::process::Command::new(launcher).spawn();
    }
}
