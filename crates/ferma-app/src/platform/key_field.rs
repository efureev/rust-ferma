//! FR-WIN-11: the field of the settings window that takes a shortcut as it is pressed.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSBeep, NSBezierPath, NSControl, NSEvent, NSEventModifierFlags, NSResponder, NSTextAlignment,
    NSTextField, NSView,
};
use objc2_foundation::{NSObject, NSRect, NSString};

use super::{app, hotkey};
use crate::quick;

pub struct Ivars {
    waits: Cell<bool>,
    /// What it shows when it does not wait.
    sign: RefCell<String>,
}

define_class!(
    // SAFETY: NSTextField has no subclassing requirements; KeyField does not implement Drop.
    #[unsafe(super(NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaKeyField"]
    #[ivars = Ivars]
    pub struct KeyField;

    impl KeyField {
        #[unsafe(method(acceptsFirstResponder))]
        fn acceptsFirstResponder(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeKeyView))]
        fn canBecomeKeyView(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouseDown(&self, _event: &NSEvent) {
            self.wait();
        }

        /// VoiceOver's press.
        #[unsafe(method(accessibilityPerformPress))]
        fn accessibilityPerformPress(&self) -> bool {
            self.wait();
            true
        }

        #[unsafe(method(keyDown:))]
        fn keyDown(&self, event: &NSEvent) {
            if self.ivars().waits.get() {
                self.take(event);
            } else if matches!(event.keyCode(), 36 | 49 | 76) {
                self.wait();
            } else {
                // SAFETY: the event it was given, to the class above.
                unsafe { msg_send![super(self), keyDown: event] }
            }
        }

        /// Shortcuts of the menus come here first: Cmd+T must not open a tab while it waits.
        #[unsafe(method(performKeyEquivalent:))]
        fn performKeyEquivalent(&self, event: &NSEvent) -> bool {
            let waits = self.ivars().waits.get();
            if waits {
                self.take(event);
            }
            waits
        }

        #[unsafe(method(resignFirstResponder))]
        fn resignFirstResponder(&self) -> bool {
            self.done();
            true
        }

        #[unsafe(method(drawFocusRingMask))]
        fn drawFocusRingMask(&self) {
            NSBezierPath::fillRect(self.bounds());
        }

        #[unsafe(method(focusRingMaskBounds))]
        fn focusRingMaskBounds(&self) -> NSRect {
            self.bounds()
        }
    }
);

impl KeyField {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<KeyField> {
        let this = Self::alloc(mtm).set_ivars(Ivars { waits: Cell::new(false), sign: RefCell::default() });
        // SAFETY: NSTextField's designated initializer.
        let this: Retained<KeyField> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.setEditable(false);
        this.setSelectable(false);
        this.setBezeled(true);
        this.setDrawsBackground(true);
        this.setAlignment(NSTextAlignment::Center);
        this.setAccessibilityLabel(Some(&NSString::from_str("Quick terminal shortcut")));
        this.setAccessibilityHelp(Some(&NSString::from_str("Press it, then the new keys. Esc keeps the old ones.")));
        this
    }

    pub fn show(&self, sign: String) {
        *self.ivars().sign.borrow_mut() = sign;
        self.write();
    }

    fn write(&self) {
        let sign = self.ivars().sign.borrow();
        self.setStringValue(&NSString::from_str(if self.ivars().waits.get() { "Press keys…" } else { &sign }));
    }

    pub fn waits(&self) -> bool {
        self.ivars().waits.get()
    }

    /// The next key pressed is the shortcut; the one in force must reach the field too.
    pub fn wait(&self) {
        let Some(window) = self.window() else { return };
        window.makeFirstResponder(Some(self));
        self.ivars().waits.set(true);
        app::quick::field_waits(true);
        self.write();
        app::later_settings(|a| a.settings_keys_wait());
    }

    /// It waits no more: with the shortcut it had, or the one just taken.
    pub fn done(&self) {
        if self.ivars().waits.replace(false) {
            app::quick::field_waits(false);
            self.write();
            app::later_settings(|a| a.settings_keys_wait());
        }
    }

    fn take(&self, event: &NSEvent) {
        if event.isARepeat() {
            return;
        }
        let has = |f| event.modifierFlags().contains(f);
        let (cmd, ctrl) = (has(NSEventModifierFlags::Command), has(NSEventModifierFlags::Control));
        let (alt, shift) = (has(NSEventModifierFlags::Option), has(NSEventModifierFlags::Shift));
        let code = event.keyCode();
        if !(cmd || ctrl || alt) && (code == 53 || code == 48) {
            // Esc keeps the old one, Tab goes on through the window.
            self.done();
            if code == 48
                && let Some(w) = self.window()
            {
                if shift { w.selectPreviousKeyView(None) } else { w.selectNextKeyView(None) }
            }
            return;
        }
        match quick::pressed(code, hotkey::keyboard(), (cmd, ctrl, alt, shift)) {
            Some(s) => app::later_settings(move |a| a.settings_shortcut(s)),
            None => NSBeep(),
        }
    }
}
