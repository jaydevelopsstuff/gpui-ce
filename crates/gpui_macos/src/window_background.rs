//! Background windows, for an app driven by a harness (UI tests) on a Mac
//! someone is using: switched on, the app never activates, its windows open
//! below every other app's normal windows without becoming key, and they keep
//! drawing while covered. One of them is the *simulated* key window: reported
//! active (`is_active`, `active_window`, the activation callback) as the key
//! window of an active app would be, so the app behaves as it does in front.
//!
//! The window ordered in or activated last takes it; as it closes, it passes
//! to the frontmost of the others. What AppKit says about key windows is
//! ignored meanwhile.

use super::*;
use std::sync::atomic::AtomicUsize;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// The simulated key window's address, or 0. Main thread only, as AppKit is.
static KEY: AtomicUsize = AtomicUsize::new(0);

/// Below `NSNormalWindowLevel`: under every other app's windows, over the desktop.
pub(super) const LEVEL: NSInteger = -1;

/// Switches background windows on or off, before any window opens.
pub fn set_background_windows(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub(super) fn is_key(native_window: ObjcId) -> bool {
    KEY.load(Ordering::Relaxed) == native_window as usize
}

pub(super) fn key_window() -> Option<ObjcId> {
    match KEY.load(Ordering::Relaxed) {
        0 => None,
        address => Some(address as ObjcId),
    }
}

/// A window opening: below other apps' windows if it's a `normal` one
/// (a pop-up keeps its level), ordered in without becoming key, and the
/// simulated key window if it takes `focus`.
pub(super) unsafe fn opened(native_window: ObjcId, normal: bool, focus: bool, show: bool) {
    unsafe {
        if normal {
            native_window.setLevel_(LEVEL);
        }
        if show {
            native_window.orderFront_(NIL);
            if focus {
                make_key(native_window);
            }
        }
    }
}

/// Makes `native_window` the simulated key window, telling the one it
/// replaces it isn't anymore.
pub(super) fn make_key(native_window: ObjcId) {
    let previous = KEY.swap(native_window as usize, Ordering::Relaxed);
    if previous == native_window as usize {
        return;
    }
    if previous != 0 {
        unsafe { key_status_changed(previous as ObjcId, false) };
    }
    unsafe { key_status_changed(native_window, true) };
}

/// As `native_window` closes: the frontmost other open window takes over
/// if it was the simulated key window (not one gpui has already released,
/// whose own close is still to come).
pub(super) fn closing(native_window: ObjcId) {
    if !is_key(native_window) {
        return;
    }
    KEY.store(0, Ordering::Relaxed);
    let next = unsafe {
        let app: ObjcId = msg_send![class!(NSApplication), sharedApplication];
        let windows: ObjcId = msg_send![app, orderedWindows];
        let count: NSUInteger = msg_send![windows, count];
        (0..count)
            .map(|index| -> ObjcId { msg_send![windows, objectAtIndex: index] })
            .find(|&window| {
                if window == native_window {
                    return false;
                }
                let is_gpui_window: Bool = msg_send![window, isKindOfClass: &*WINDOW_CLASS];
                let visible: Bool = msg_send![window, isVisible];
                if !is_gpui_window.as_bool() || !visible.as_bool() {
                    return false;
                }
                let window_state = get_window_state(&*window);
                let state = window_state.lock();
                !state.closed.load(Ordering::Acquire) && !state.released
            })
    };
    if let Some(next) = next {
        make_key(next);
    }
}

/// What `window_did_change_key_status` does as a window becomes or stops
/// being key, for the simulated key window.
unsafe fn key_status_changed(native_window: ObjcId, is_active: bool) {
    let window_state = unsafe { get_window_state(&*native_window) };
    let (executor, a11y_events) = {
        let mut lock = window_state.lock();
        lock.cursor_visible.store(true, Ordering::Relaxed);
        if is_active {
            lock.activated_least_once = true;
        }
        let a11y_events = lock
            .accesskit_adapter
            .as_mut()
            .and_then(|adapter| adapter.update_view_focus_state(is_active));
        (lock.foreground_executor.clone(), a11y_events)
    };
    if let Some(events) = a11y_events {
        events.raise();
    }
    executor
        .spawn(async move {
            let mut lock = window_state.as_ref().lock();
            if is_active {
                lock.move_traffic_light();
            }
            if let Some(mut callback) = lock.activate_callback.take() {
                drop(lock);
                callback(is_active);
                window_state.lock().restore_activate_callback(callback);
            }
        })
        .detach();
}
