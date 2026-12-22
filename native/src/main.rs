#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_gpui;

fn main() {
    if let Err(error) = desktop_gpui::run() {
        eprintln!("ZagSIP: {error}");
        if !std::env::args().any(|arg| arg == "--self-test") {
            rfd::MessageDialog::new()
                .set_title("ZagSIP")
                .set_description(&error)
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        std::process::exit(1);
    }
}
