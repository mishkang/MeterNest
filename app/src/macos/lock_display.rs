// The lock screen has its own timeout even when displaysleep is zero.
// Observe this login session only. Never simulate activity or request a wake.
use super::power::PowerAssertion;
use crate::core::Core;
use objc2_foundation::NSString;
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

pub fn configure(core: &mut Core, enabled: bool) {
    let state = &mut core.lock_display;
    if state.enabled == enabled {
        return;
    }
    state.generation += 1;
    state.enabled = enabled;
    state.assertion = None;
    if enabled {
        let generation = state.generation;
        check(core, generation);
    }
}

fn check(core: &mut Core, generation: u64) {
    let state = &mut core.lock_display;
    if !state.enabled || state.generation != generation {
        return;
    }
    state.update(locked());
    core.handle
        .post_after(2000, Box::new(move |core| check(core, generation)));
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
