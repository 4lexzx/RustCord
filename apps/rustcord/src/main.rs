#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The program itself lives in the library (`src/lib.rs`), so the same code
// builds the desktop program and the Android app (see `src/android.rs`).

fn main() -> eframe::Result<()> {
    rustcord::run_desktop()
}
