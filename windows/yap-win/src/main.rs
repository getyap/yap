#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app_state;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod clipboard;
// Modules marked `any(windows, test)` are free of Win32 calls, so their tests run on every platform.
#[cfg(any(windows, test))]
mod downloads;
#[cfg(windows)]
mod hud;
#[cfg(windows)]
mod log;
#[cfg(any(windows, test))]
mod recordings;
#[cfg(windows)]
mod shortcuts;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui_ipc;
#[cfg(any(windows, test))]
mod ui_link;
#[cfg(any(windows, test))]
mod ui_proto;
#[cfg(windows)]
mod ui_window;
#[cfg(windows)]
mod updater;

// `#[implement]` expands to `::windows_core::...` paths, but only the `windows` crate is a direct
// dependency. Pointing that name at this crate and re-exporting what the macro uses avoids adding
// one. Remove both once `windows-core` is a dependency.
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
    eprintln!("yap-win targets Windows only. Build with --target x86_64-pc-windows-msvc.");
}

#[cfg(windows)]
fn main() {
    log::init();
    yap_log!(
        "yap v{} starting (pid={}, log={})",
        updater::CURRENT_VERSION,
        std::process::id(),
        log::log_path().display()
    );
    if let Err(err) = run_windows() {
        yap_log!("fatal error: {err}");
    }
}

#[cfg(windows)]
fn run_windows() -> std::result::Result<(), String> {
    use std::cell::RefCell;
    use std::sync::mpsc;
    use std::sync::Arc;

    use windows::core::w;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::Controls::{
        InitCommonControlsEx, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
        PostMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WNDCLASSW,
    };
    use yap_core::shortcut::YapEvent;

    use crate::app_state::{
        AppController, AppDispatcher, AppMsg, WM_APP_OPEN_WINDOW, WM_APP_TOGGLE, WM_APP_WAKE,
    };

    const COORD_CLASS_NAME: windows::core::PCWSTR = w!("YapSingleInstanceMsgWnd");

    thread_local! {
        static APP_STATE: RefCell<Option<(AppController, mpsc::Receiver<AppMsg>)>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn coord_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_APP_WAKE => {
                APP_STATE.with(|cell| {
                    if let Some((app, rx)) = cell.borrow_mut().as_mut() {
                        while let Ok(m) = rx.try_recv() {
                            app.handle_msg(m);
                        }
                    }
                });
                LRESULT(0)
            }
            WM_APP_TOGGLE => {
                APP_STATE.with(|cell| {
                    if let Some((app, _)) = cell.borrow_mut().as_mut() {
                        app.handle_msg(AppMsg::Event(YapEvent::Toggle));
                    }
                });
                LRESULT(0)
            }
            WM_APP_OPEN_WINDOW => {
                APP_STATE.with(|cell| {
                    if let Some((app, _)) = cell.borrow_mut().as_mut() {
                        app.handle_msg(AppMsg::OpenWindow(None));
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let wants_toggle = args.iter().any(|a| a == "--toggle");
    let wants_window = args.iter().any(|a| a == "--window");

    // 1. Single-instance mutex check.
    let mutex = unsafe {
        CreateMutexW(None, false, w!("Local\\io.github.mohiwalla.yap.single_instance"))
            .map_err(|e| format!("CreateMutexW failed: {e}"))?
    };
    let already_running = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
    if already_running {
        if let Ok(existing) = unsafe { FindWindowW(COORD_CLASS_NAME, None) } {
            if !existing.0.is_null() {
                let msg = if wants_toggle {
                    WM_APP_TOGGLE
                } else {
                    WM_APP_OPEN_WINDOW
                };
                unsafe {
                    let _ = PostMessageW(existing, msg, WPARAM(0), LPARAM(0));
                }
            }
        }
        unsafe {
            let _ = CloseHandle(mutex);
        }
        return Ok(());
    }

    // 2. Per-Monitor V2 DPI awareness, COM, Common Controls.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_TAB_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }

    // 3. Create hidden coordinator message window.
    let hinstance = unsafe { GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))? };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(coord_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: COORD_CLASS_NAME,
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }
    let coord_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            COORD_CLASS_NAME,
            w!("YapCoordinator"),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW coordinator: {e}"))?
    };

    // 4. Start Tokio runtime and AppController.
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );

    let (tx, rx) = mpsc::channel();
    let dispatcher = AppDispatcher::new(tx, coord_hwnd);
    let mut controller = AppController::new(rt.clone(), dispatcher.clone())?;

    if wants_window {
        controller.handle_msg(AppMsg::OpenWindow(None));
    } else if wants_toggle {
        controller.handle_msg(AppMsg::Event(YapEvent::Toggle));
    }

    APP_STATE.with(|cell| {
        *cell.borrow_mut() = Some((controller, rx));
    });

    // 5. Standard Win32 message loop.
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // 6. Clean teardown.
    APP_STATE.with(|cell| {
        if let Some((mut app, _)) = cell.borrow_mut().take() {
            app.shutdown();
        }
    });
    // Dropping the runtime would wait for a model that is still loading or transcribing, and keep
    // an update from replacing yap.exe. The limit leaves time to finish saving a dictation.
    if let Ok(rt) = Arc::try_unwrap(rt) {
        rt.shutdown_timeout(std::time::Duration::from_secs(3));
    }
    unsafe {
        let _ = DestroyWindow(coord_hwnd);
        CoUninitialize();
        let _ = CloseHandle(mutex);
    }

    Ok(())
}
