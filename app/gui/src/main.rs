#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    lightdown_gui::desktop()
}

#[cfg(target_os = "android")]
fn main() {}
