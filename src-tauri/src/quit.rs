//! Asks before the app quits while agents work, because quitting stops them.
//!
//! macOS asks the app each time something wants it to quit: the menu, the
//! Dock, logging out. Closing the window quits too, so it goes the same way.

use hub_core::hub::{AgentStatus, Hub};
use std::sync::Arc;
use tauri::{AppHandle, Manager};

fn agents_work(app: &AppHandle) -> bool {
    let Some(hub) = app.try_state::<Arc<Hub>>() else { return false };
    hub.agent_statuses().values().any(|s| matches!(s, AgentStatus::Working | AgentStatus::Starting))
}

/// Call once, as the app starts.
pub fn ask_first(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        let _ = tao::platform::macos::MAY_QUIT.set(Box::new(move || !agents_work(&app) || said_quit()));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// The window is about to close. True keeps it open: the question comes next.
pub fn window_closing(app: &AppHandle) -> bool {
    if !cfg!(target_os = "macos") || !agents_work(app) {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::{msg_send, runtime::AnyObject, sel, MainThreadMarker};
        let Some(main) = MainThreadMarker::new() else { return false };
        let mac = objc2_app_kit::NSApplication::sharedApplication(main);
        let nothing: Option<&AnyObject> = None;
        // A moment later, not while the window is still handling the click.
        let _: () = unsafe { msg_send![&*mac, performSelector: sel!(terminate:), withObject: nothing, afterDelay: 0f64] };
    }
    true
}

#[cfg(target_os = "macos")]
fn said_quit() -> bool {
    use objc2_foundation::ns_string;
    // macOS asks on the main thread. Elsewhere there's no way to ask.
    let Some(main) = objc2::MainThreadMarker::new() else { return true };
    let alert = objc2_app_kit::NSAlert::new(main);
    alert.setMessageText(ns_string!("Agents are still working"));
    alert.setInformativeText(ns_string!("Quitting stops them. Files they already saved stay."));
    alert.addButtonWithTitle(ns_string!("Keep Working"));
    let quit = alert.addButtonWithTitle(ns_string!("Quit"));
    quit.setHasDestructiveAction(true);
    // Asked from the Dock, the app may be behind other windows.
    #[allow(deprecated)] // The newer call needs macOS 14.
    objc2_app_kit::NSApplication::sharedApplication(main).activateIgnoringOtherApps(true);
    alert.runModal() == objc2_app_kit::NSAlertSecondButtonReturn
}
