#![cfg_attr(not(test), windows_subsystem = "windows")]
mod bundle;
mod system;
mod ui;

fn main() {
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    if let Some(code) = system::cli() {
        std::process::exit(code)
    }
    if system::show_existing() {
        return;
    }
    std::process::exit(ui::run());
}
