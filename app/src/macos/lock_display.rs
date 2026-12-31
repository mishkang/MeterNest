// The lock screen has its own timeout even when displaysleep is zero.
// Observe this login session only. Never simulate activity or request a wake.
use super::power::PowerAssertion;
use crate::core::{Core, CoreHandle};
use block2::RcBlock;
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::NSString;
use std::cell::RefCell;
use std::ffi::c_void;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFRelease(value: *mut c_void);
    static kCFBooleanTrue: *const c_void;
}

fn locked() -> bool {
    let key = NSString::from_str("CGSSessionScreenIsLocked");
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return false;
        }
        let value = CFDictionaryGetValue(session, (&*key as *const NSString).cast());
        let result = value == kCFBooleanTrue;
        CFRelease(session.cast_mut());
        result
    }
}

#[derive(Default)]
pub struct State {
    enabled: bool,
    generation: u64,
    assertion: Option<PowerAssertion>,
}

// Notification tokens stay on the AppKit thread. The core owns the assertion.
struct Observer {
    center: Retained<AnyObject>,
    token: Retained<AnyObject>,
}

impl Drop for Observer {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![&*self.center, removeObserver: &*self.token];
        }
    }
}

thread_local! {
    static OBSERVERS: RefCell<Vec<Observer>> = const { RefCell::new(Vec::new()) };
}

fn listen(handle: CoreHandle, generation: u64) -> Vec<Observer> {
    unsafe {
        let distributed: Retained<AnyObject> = msg_send![
            AnyClass::get(c"NSDistributedNotificationCenter").unwrap(),
            defaultCenter
        ];
        let workspace: Retained<AnyObject> =
            msg_send![AnyClass::get(c"NSWorkspace").unwrap(), sharedWorkspace];
        let local: Retained<AnyObject> = msg_send![&*workspace, notificationCenter];
        [
            (&distributed, "com.apple.screenIsLocked"),
            (&distributed, "com.apple.screenIsUnlocked"),
            (&local, "NSWorkspaceDidWakeNotification"),
            (&local, "NSWorkspaceSessionDidBecomeActiveNotification"),
        ]
        .into_iter()
        .map(|(center, name)| {
            let handle = handle.clone();
            let callback = RcBlock::new(move |_: *mut AnyObject| {
                // Notifications are hints. Check our own session, then allow for
                // the session dictionary to settle after a transition.
                handle.post_job(Box::new(move |core| check(core, generation)));
                handle.post_after(500, Box::new(move |core| check(core, generation)));
            });
            let token: Retained<AnyObject> = msg_send![&**center,
                addObserverForName: &*NSString::from_str(name),
                object: std::ptr::null::<AnyObject>(),
                queue: std::ptr::null::<AnyObject>(),
                usingBlock: &*callback
            ];
            Observer {
                center: center.clone(),
                token,
            }
        })
        .collect()
    }
}

pub fn configure(core: &mut Core, enabled: bool) {
    let state = &mut core.lock_display;
    if state.enabled == enabled {
        return;
    }
    state.generation += 1;
    state.enabled = enabled;
    state.assertion = None;
    let generation = state.generation;
    let handle = core.handle.clone();
    let _ = core.app.run_on_main_thread(move || {
        OBSERVERS.with_borrow_mut(|observers| {
            observers.clear();
            if enabled {
                *observers = listen(handle.clone(), generation);
                handle.post_job(Box::new(move |core| check(core, generation)));
            }
        });
    });
}

fn check(core: &mut Core, generation: u64) {
    let state = &mut core.lock_display;
    if state.enabled && state.generation == generation {
        state.update(locked());
    }
}

impl State {
    fn update(&mut self, locked: bool) {
        if !self.enabled || !locked {
            self.assertion = None;
        } else if self.assertion.is_none() {
            self.assertion =
                PowerAssertion::create("PreventUserIdleDisplaySleep", "MeterNest locked display");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_unlock_and_disable_release_only_the_display_request() {
        let mut state = State::default();
        state.update(true);
        assert!(state.assertion.is_none());
        state.enabled = true;
        state.update(false);
        assert!(state.assertion.is_none());
        let warmup = PowerAssertion::start().unwrap();
        state.update(true);
        assert!(state.assertion.is_some());
        state.update(false);
        assert!(state.assertion.is_none());
        state.update(true);
        assert!(state.assertion.is_some());
        state.enabled = false;
        state.update(true);
        assert!(state.assertion.is_none());
        drop(warmup);
    }
}
