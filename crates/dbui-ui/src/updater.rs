//! AppKit and GPUI both run on the main thread. Ask the live window before
//! installing, including after a long download or an automatic check.
use crate::DbUi;
use gpui::{AsyncApp, WindowHandle};
use std::{cell::RefCell, ffi::c_char, ptr};

unsafe extern "C" {
    fn amberbeak_start_updater(blocker: extern "C" fn() -> *const c_char);
    fn amberbeak_check_for_updates();
    fn amberbeak_automatic_checks() -> bool;
    fn amberbeak_set_automatic_checks(enabled: bool);
}

thread_local! {
    static WINDOW: RefCell<Option<(WindowHandle<DbUi>, AsyncApp)>> = const { RefCell::new(None) };
}

extern "C" fn restart_blocker() -> *const c_char {
    // Never unwind through Objective-C. A closing or re-entrant window is
    // not permission to terminate. All returned pointers are static.
    std::panic::catch_unwind(|| {
        WINDOW.with(|state| {
            let mut state = state.try_borrow_mut().ok()?;
            let (window, cx) = state.as_mut()?;
            window.update(cx, |view, _, _| view.update_blocker()).ok()
        })
    })
    .ok()
    .flatten()
    .unwrap_or(Some(c"Wait for AmberBeak to finish its current operation."))
    .map_or(ptr::null(), |message| message.as_ptr())
}

pub fn start(window: WindowHandle<DbUi>, cx: AsyncApp) {
    WINDOW.with(|state| state.replace(Some((window, cx))));
    // SAFETY: called once on the main thread after the GPUI window opens.
    // The function pointer is valid for the lifetime of the process.
    unsafe { amberbeak_start_updater(restart_blocker) }
}

pub fn check() {
    // SAFETY: invoked by the main-thread application menu.
    unsafe { amberbeak_check_for_updates() }
}

pub fn automatic_checks() -> bool {
    // SAFETY: settings are opened and saved on the main thread.
    unsafe { amberbeak_automatic_checks() }
}

pub fn set_automatic_checks(enabled: bool) {
    // SAFETY: as above, with a C-compatible boolean.
    unsafe { amberbeak_set_automatic_checks(enabled) }
}
