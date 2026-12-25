#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../../../crates/yap-core/src/fuzzy_search.rs"]
mod fuzzy_search;
mod layout;
mod proto;
mod state;
mod theme;

#[cfg(windows)]
mod d2d;
#[cfg(windows)]
mod ipc;
#[cfg(windows)]
mod shortcut_capture;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod window;

// `#[implement]` expands to `::windows_core::...` paths; re-export from `windows::core`
// to avoid pulling an extra direct dependency into YapUI.
#[cfg(windows)]
extern crate self as windows_core;
#[cfg(windows)]
#[doc(hidden)]
pub use windows::core::{
    imp, AsImpl, ComObject, ComObjectInner, ComObjectInterface, IInspectable, IInspectable_Vtbl,
    IUnknown, IUnknownImpl, Interface, InterfaceRef, Result, Type, DYNAMIC_CAST_IID, GUID, HRESULT,
};

#[cfg(not(windows))]
fn main() {
    eprintln!("YapUI targets Windows. Build with --target x86_64-pc-windows-msvc.");
}

#[cfg(windows)]
fn main() {
    use std::sync::Arc;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, MSG,
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let wants_onboarding = args.iter().any(|a| a.eq_ignore_ascii_case("--onboarding"));
    let mut initial_tab = state::Tab::History;
    for pair in args.windows(2) {
        if pair[0].eq_ignore_ascii_case("--tab") {
            initial_tab = state::Tab::parse(&pair[1]);
        }
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let ipc = Arc::new(ipc::IpcClient::start());
    let mode = if wants_onboarding {
        window::WindowMode::Onboarding
    } else {
        window::WindowMode::Main
    };

    if window::create_window(mode, initial_tab, Arc::clone(&ipc)).is_ok() {
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    drop(ipc);
    unsafe {
        CoUninitialize();
    }
}
