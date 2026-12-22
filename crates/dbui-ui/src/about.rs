//! About is available even in local builds that do not include the updater.

use crate::AboutAmberBeak;
use gpui::App;

pub(super) const TITLE: &str = "About AmberBeak";
pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc's msg_send! checks its own cargo-clippy feature.
pub(super) fn show(_: &AboutAmberBeak, _: &mut App) {
    use cocoa::appkit::NSApplication;
    use cocoa::base::{id, nil};
    use cocoa::foundation::{NSAutoreleasePool, NSDictionary, NSString};
    use objc::{msg_send, sel, sel_impl};

    unsafe extern "C" {
        static NSAboutPanelOptionApplicationName: id;
        static NSAboutPanelOptionApplicationVersion: id;
        static NSAboutPanelOptionVersion: id;
    }

    // SAFETY: GPUI delivers application actions on the AppKit main thread.
    // The dictionary retains the strings until AppKit has consumed them.
    unsafe {
        let string = |s: &str| NSString::alloc(nil).init_str(s).autorelease();
        let keys = [
            NSAboutPanelOptionApplicationName,
            NSAboutPanelOptionApplicationVersion,
            NSAboutPanelOptionVersion,
        ];
        // cargo run has no Info.plist. In a bundle both version fields are
        // identical, so suppress the duplicate parenthesized build number.
        let values = [string("AmberBeak"), string(VERSION), string("")];
        let options = NSDictionary::dictionaryWithObjects_forKeys_count_(
            nil,
            values.as_ptr(),
            keys.as_ptr(),
            keys.len() as _,
        );
        let app = NSApplication::sharedApplication(nil);
        let _: () = msg_send![app, orderFrontStandardAboutPanelWithOptions: options];
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) use show_prompt as show;

#[cfg(any(not(target_os = "macos"), test))]
pub(super) fn show_prompt(_: &AboutAmberBeak, cx: &mut App) {
    // Finish dispatching the menu action before borrowing the window again.
    if let Some(handle) = cx.active_window() {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                drop(window.prompt(
                    gpui::PromptLevel::Info,
                    TITLE,
                    Some(&format!("Version {VERSION}")),
                    &[gpui::PromptButton::ok("OK")],
                    cx,
                ));
            });
        });
    }
}
