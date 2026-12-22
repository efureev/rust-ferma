//! FR-WIN-11: the shortcut that calls the quick terminal in any app. Carbon's hot keys: macOS
//! gives Ferma the shortcuts it asked for and no other key, so no permission is needed. The
//! functions are declared here: no crate for six of them.

use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::quick::{Keyboard, System, codes};
use ferma_config::Shortcut;

#[repr(C)]
#[derive(Clone, Copy)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

type Handler = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: usize,
        kinds: *const EventType,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    fn CopySymbolicHotKeys(out: *mut *mut NSArray<NSDictionary<NSString, AnyObject>>) -> i32;
    fn LMGetKbdType() -> u8;
    fn KBGetLayoutType(keyboard: i16) -> u32;
}

const KEYBOARD_EVENTS: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const OURS: u32 = u32::from_be_bytes(*b"Frma");

const CMD: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

/// The shortcut held at macOS; let go, it is other apps' again.
pub struct Keys(Vec<*mut c_void>);

impl Drop for Keys {
    fn drop(&mut self) {
        for k in self.0.drain(..) {
            // SAFETY: a key RegisterEventHotKey gave and nobody let go; the main thread (the
            // pointers keep `Keys` on the thread that made it).
            unsafe { UnregisterEventHotKey(k) };
        }
    }
}

/// macOS calls it on the main thread, also while a question of Ferma is open. Holding the keys
/// is one press: no event comes for the repeats.
unsafe extern "C-unwind" fn pressed(_next: *mut c_void, _event: *mut c_void, _data: *mut c_void) -> i32 {
    super::app::quick::pressed();
    0
}

/// Asks macOS for the shortcut in every app; the error is macOS's number.
pub fn register(s: &Shortcut) -> Result<Keys, i32> {
    // The scenarios call the handler: a real key would be taken from the user and from another Ferma.
    if cfg!(feature = "appkit-tests") {
        return Ok(Keys(Vec::new()));
    }
    thread_local!(static LISTENS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    // SAFETY: no arguments; the target of this app's events, never let go.
    let target = unsafe { GetApplicationEventTarget() };
    if !LISTENS.get() {
        let kind = EventType { class: KEYBOARD_EVENTS, kind: HOT_KEY_PRESSED };
        // SAFETY: one event kind, read during the call; the handler is a function of this
        // program and takes no data; no reference to the handler is asked for.
        let e = unsafe { InstallEventHandler(target, pressed, 1, &kind, std::ptr::null_mut(), std::ptr::null_mut()) };
        if e != 0 {
            return Err(e);
        }
        LISTENS.set(true);
    }
    let mods = [(s.cmd, CMD), (s.shift, SHIFT), (s.alt, OPTION), (s.ctrl, CONTROL)];
    let mods = mods.iter().filter(|m| m.0).fold(0, |a, m| a | m.1);
    let mut keys = Keys(Vec::new());
    for (i, code) in codes(s).into_iter().enumerate() {
        let mut key = std::ptr::null_mut();
        let id = HotKeyId { signature: OURS, id: i as u32 };
        // SAFETY: plain numbers, this app's event target and a place for the key on the stack.
        let e = unsafe { RegisterEventHotKey(u32::from(code), mods, id, target, 0, &mut key) };
        if e != 0 {
            // Those asked for already go with `keys`: all of the shortcut or nothing.
            return Err(e);
        }
        keys.0.push(key);
    }
    Ok(keys)
}

/// The keyboard typed on last.
pub fn keyboard() -> Keyboard {
    // SAFETY: both take and give plain numbers; called on the main thread.
    match unsafe { KBGetLayoutType(i16::from(LMGetKbdType())) }.to_be_bytes() {
        [b'J', b'I', b'S', _] => Keyboard::Jis,
        [b'I', b'S', b'O', _] => Keyboard::Iso,
        _ => Keyboard::Ansi,
    }
}

/// The shortcuts macOS uses itself and has on now (System Settings → Keyboard Shortcuts).
pub fn system() -> Vec<System> {
    let mut list = std::ptr::null_mut();
    // SAFETY: a place for the array on the stack; it is ours to release when the call succeeds.
    let list = unsafe {
        if CopySymbolicHotKeys(&mut list) != 0 {
            return Vec::new();
        }
        Retained::from_raw(list)
    };
    let number = |d: &NSDictionary<NSString, AnyObject>, key: &str| {
        let v = d.objectForKey(&NSString::from_str(key))?;
        v.downcast::<NSNumber>().ok().map(|n| n.as_i64())
    };
    let Some(list) = list else { return Vec::new() };
    list.iter()
        .filter(|d| number(d, "kHISymbolicHotKeyEnabled").is_some_and(|on| on != 0))
        .filter_map(|d| {
            let mods = number(&d, "kHISymbolicHotKeyModifiers")? as u32;
            Some(System {
                // 65535: a shortcut without a key.
                code: u16::try_from(number(&d, "kHISymbolicHotKeyCode")?).ok().filter(|c| *c != u16::MAX)?,
                cmd: mods & CMD != 0,
                shift: mods & SHIFT != 0,
                alt: mods & OPTION != 0,
                ctrl: mods & CONTROL != 0,
            })
        })
        .collect()
}
