//! C++ bridge for the Qt6 / Kirigami application and QML engine.

#[cxx::bridge]
pub mod ffi {
    extern "Rust" {
        fn log_opened(tab: &str);
    }

    unsafe extern "C++" {
        include!("yap-linux/src/window/app.h");

        fn run_window(initial_tab: &str) -> i32;
        fn activate_window(tab: &str);
        fn close_window();
    }
}

use super::log_opened;
