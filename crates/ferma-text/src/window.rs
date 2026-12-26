//! The window itself: AppKit, the platform layer of `ferma-text`.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use ferma_text::markup::{self, Block};
use ferma_text::{MAX_BUTTONS, Say, Theme, Told};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSAutoresizingMaskOptions, NSBackgroundColorAttributeName, NSBackingStoreType,
    NSBezelStyle, NSBox, NSBoxType, NSButton, NSColor, NSEvent, NSEventModifierFlags, NSEventType, NSFont,
    NSFontAttributeName, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSLineBreakMode,
    NSLinkAttributeName, NSMenu, NSMenuItem, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSScreen,
    NSScrollView, NSTextAlignment, NSTextField, NSTextTab, NSTextView, NSTitlebarSeparatorStyle, NSUnderlineStyle,
    NSUnderlineStyleAttributeName, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSDictionary, NSMutableAttributedString, NSNumber, NSObject, NSObjectProtocol,
    NSPoint, NSRange, NSRect, NSSize, NSString, NSURL,
};

const WIDTH: f64 = 620.0;
const HEIGHT: f64 = 560.0;
/// No narrower: two buttons and the link still fit.
const NARROW: f64 = 420.0;
/// From the edge of the window to the text.
const SIDE: f64 = 22.0;
/// What a label and a button without a border keep free at their sides.
const INSET: f64 = 2.0;
/// The bar with the buttons.
const BOTTOM: f64 = 52.0;

/// What was said so far.
#[derive(Default)]
struct Shown {
    theme: Option<Theme>,
    title: String,
    header: String,
    note: String,
    status: String,
    text: String,
    link: Option<(String, String)>,
    buttons: Vec<Button>,
}

#[derive(Clone, PartialEq)]
struct Button {
    id: String,
    label: String,
    main: bool,
}

/// A button that has just come to its place is not what the hand was after: the second click of a
/// double one was meant for what had been there, in this window or under it.
const HAND: Duration = Duration::from_millis(500);
/// Lines about the bottom come together; what is between them is never laid out.
const TOGETHER: Duration = Duration::from_millis(50);

/// What the parts around the text are made of. The same again, they stay as they are: a button made
/// anew loses the press that is on it, and the keyboard.
#[derive(Clone, PartialEq)]
struct Parts {
    header: String,
    note: String,
    link: Option<(String, String)>,
    buttons: Vec<Button>,
    theme: Option<Theme>,
    size: NSSize,
}

/// The colours of the theme, or the system's when none was said.
struct Colors {
    ground: Retained<NSColor>,
    text: Retained<NSColor>,
    quiet: Retained<NSColor>,
    link: Retained<NSColor>,
}

impl Colors {
    fn of(theme: Option<Theme>) -> Colors {
        let Some(t) = theme else {
            return Colors {
                ground: NSColor::windowBackgroundColor(),
                text: NSColor::labelColor(),
                quiet: NSColor::secondaryLabelColor(),
                link: NSColor::linkColor(),
            };
        };
        let color = |c: [u8; 3]| {
            let [r, g, b] = c.map(|v| f64::from(v) / 255.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
        };
        Colors { ground: color(t.ground), text: color(t.text), quiet: color(t.quiet), link: color(t.link) }
    }
}

#[derive(Clone)]
struct Views {
    window: Retained<Window>,
    scroll: Retained<NSScrollView>,
    text: Retained<NSTextView>,
    status: Retained<NSTextField>,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
    static VIEWS: RefCell<Option<Views>> = const { RefCell::new(None) };
    /// Everything but the text: made anew when it changes.
    static AROUND: RefCell<Vec<Retained<NSView>>> = const { RefCell::new(Vec::new()) };
    static PARTS: RefCell<Option<Parts>> = const { RefCell::new(None) };
    /// Where each button is from the right edge, where they all are, and since when it is seen there.
    static PLACES: RefCell<Vec<(String, NSRect, Instant)>> = const { RefCell::new(Vec::new()) };
    /// Something about the bottom was said and is not laid out yet.
    static UNSETTLED: Cell<bool> = const { Cell::new(false) };
}

/// The views, with nothing borrowed: AppKit calls back in the middle of its methods (a window that
/// does not fit the screen is made smaller while it is shown).
fn views() -> Option<Views> {
    VIEWS.with(|v| v.borrow().clone())
}

define_class!(
    // SAFETY: NSWindow has no requirements for subclasses that this one breaks; no Drop.
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaTextWindow"]
    struct Window;

    impl Window {
        /// Esc closes and Enter is the main button, whoever has the keyboard: the text takes Enter
        /// for itself, and the window alone does nothing on Esc.
        #[unsafe(method(sendEvent:))]
        fn event(&self, e: &NSEvent) {
            let plain = e.r#type() == NSEventType::KeyDown
                && !e.modifierFlags().intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control | NSEventModifierFlags::Option);
            match plain.then(|| e.keyCode()) {
                Some(53) => self.performClose(None),
                // Return and Enter of the number pad; once a press.
                Some(36 | 76) if self.defaultButtonCell().is_some() => {
                    if !e.isARepeat()
                        && let Some(main) = self.defaultButtonCell()
                    {
                        // SAFETY: the action of a button, on the main thread.
                        unsafe { main.performClick(None) }
                    }
                }
                key => {
                    // SAFETY: the method of NSWindow this one stands in for.
                    let () = unsafe { msg_send![super(self), sendEvent: e] };
                    if key == Some(48) {
                        keyboard_to_text();
                    }
                }
            }
        }
    }
);

/// How long the button takes no press yet (`HAND`); None: it is not there.
fn too_new(id: &str) -> Option<Duration> {
    let since = PLACES.with(|p| p.borrow().iter().find(|p| p.0 == id).map(|p| p.2));
    since.map(|t| HAND.saturating_sub(t.elapsed()))
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses; no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaTextTarget"]
    struct Target;

    impl Target {
        #[unsafe(method(pressed:))]
        fn pressed(&self, sender: &NSButton) {
            let at = sender.tag();
            let id = SHOWN.with(|s| s.borrow().buttons.get(at as usize).map(|b| b.id.clone()));
            let id = id.filter(|id| too_new(id) == Some(Duration::ZERO));
            if let Some(id) = id {
                crate::tell(&Told::Pressed(id));
            }
        }

        #[unsafe(method(opened:))]
        fn opened(&self, _sender: &NSButton) {
            let url = SHOWN.with(|s| s.borrow().link.as_ref().map(|l| l.0.clone()));
            if let Some(url) = url.and_then(|u| NSURL::URLWithString(&NSString::from_str(&u))) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSWindowDelegate for Target {
        /// The header wraps anew, and the bottom shares its room anew.
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _n: &AnyObject) {
            around(self.mtm());
        }

        #[unsafe(method(windowWillClose:))]
        fn closes(&self, _n: &AnyObject) {
            crate::tell(&Told::Closed);
            std::process::exit(0);
        }
    }
);

thread_local! {
    static TARGET: RefCell<Option<Retained<Target>>> = const { RefCell::new(None) };
}

fn target(mtm: MainThreadMarker) -> Retained<Target> {
    TARGET.with(|t| {
        let mut t = t.borrow_mut();
        t.get_or_insert_with(|| {
            let this = Target::alloc(mtm).set_ivars(());
            // SAFETY: init of NSObject.
            unsafe { msg_send![super(this), init] }
        })
        .clone()
    })
}

/// Before anything is said: no icon in the Dock, and the shortcuts of a window with text. An app
/// like that shows no menu bar, but its menu still takes the keys.
pub fn start(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let bar = NSMenu::new(mtm);
    let holder = NSMenuItem::new(mtm);
    let menu = NSMenu::new(mtm);
    let items: [(&str, Sel, &str); 5] = [
        ("Copy", sel!(copy:), "c"),
        ("Select All", sel!(selectAll:), "a"),
        ("Minimize", sel!(performMiniaturize:), "m"),
        ("Close", sel!(performClose:), "w"),
        // Cmd+Q here closes this window, not Ferma.
        ("Close", sel!(performClose:), "q"),
    ];
    for (name, action, key) in items {
        // SAFETY: the selectors are actions of NSText and NSWindow, found by the responder chain.
        unsafe {
            menu.addItemWithTitle_action_keyEquivalent(
                &NSString::from_str(name),
                Some(action),
                &NSString::from_str(key),
            );
        }
    }
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    app.setMainMenu(Some(&bar));
    #[cfg(debug_assertions)]
    debug::appearance(&app);
}

pub fn run(mtm: MainThreadMarker) {
    NSApplication::sharedApplication(mtm).run();
}

/// One line from whoever opened the window.
pub fn heard(say: Say) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let there = views().is_some();
    let (mut show, mut front, mut text, mut theme, mut bottom) = (false, false, false, false, false);
    #[cfg(debug_assertions)]
    let mut press = None;
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        match say {
            Say::Theme(t) => (s.theme, theme) = (Some(t), true),
            Say::Title(t) => s.title = t,
            Say::Header(t) => s.header = t,
            Say::Note(t) => s.note = t,
            Say::Status(t) => {
                (s.status, text) = (t, true);
                s.text.clear();
            }
            Say::Text(t) => {
                (s.text, text) = (t, true);
                s.status.clear();
            }
            Say::Link { url, label } => (s.link, bottom) = (Some((url, label)), true),
            Say::Button { id, label, main } if s.buttons.len() < MAX_BUTTONS => {
                (bottom, _) = (true, s.buttons.push(Button { id, label, main }));
            }
            Say::Button { .. } => {}
            Say::Clear => {
                (s.link, bottom) = (None, true);
                s.buttons.clear();
            }
            Say::Show => show = true,
            Say::Front => front = true,
            #[cfg(debug_assertions)]
            Say::Press(id) => press = Some(id),
        }
    });
    #[cfg(debug_assertions)]
    if let Some(id) = press {
        settle();
        return debug::press(&id);
    }
    if bottom && there {
        if !UNSETTLED.with(|u| u.replace(true))
            && let Ok(soon) = dispatch2::DispatchTime::try_from(TOGETHER)
        {
            let _ = dispatch2::DispatchQueue::main().after(soon, settle);
        }
        return;
    }
    if show && !there {
        open(mtm);
        (front, text, theme) = (true, true, true);
    }
    if !there && !show {
        return;
    }
    if theme {
        paint();
    }
    if text || theme {
        fill(text);
    }
    around(mtm);
    if front {
        to_front(mtm);
    }
    #[cfg(debug_assertions)]
    debug::snapshot();
}

fn to_front(mtm: MainThreadMarker) {
    // It may come over the pointer: its buttons are as new there.
    PLACES.with(|p| p.borrow_mut().iter_mut().for_each(|p| p.2 = Instant::now()));
    if let Some(v) = views() {
        v.window.deminiaturize(None);
        v.window.makeKeyAndOrderFront(None);
        // The system may refuse the focus (macOS 14 and later): then at least it is seen.
        v.window.orderFrontRegardless();
    }
    NSApplication::sharedApplication(mtm).activate();
}

fn open(mtm: MainThreadMarker) {
    let mask = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    // With larger text a small screen has less room than that.
    // On the screen with the keyboard: that of the window it was opened from.
    let screen = NSScreen::mainScreen(mtm).map(|s| s.visibleFrame());
    let room = screen.map_or(f64::MAX, |s| NSWindow::contentRectForFrameRect_styleMask(s, mask, mtm).size.height);
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT.min(room)));
    // SAFETY: the designated initializer of NSWindow; the window is kept in VIEWS, so closing it
    // must not release it once more.
    let window: Retained<Window> = unsafe {
        let w = msg_send![
            super(Window::alloc(mtm).set_ivars(())),
            initWithContentRect: rect,
            styleMask: mask,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ];
        let w: Retained<Window> = w;
        w.setReleasedWhenClosed(false);
        w
    };
    window.setContentMinSize(NSSize::new(NARROW, 260.0));
    window.setDelegate(Some(ProtocolObject::from_ref(&*target(mtm))));
    match screen {
        Some(s) => {
            let f = window.frame().size;
            let (x, y) = ((s.size.width - f.width) / 2.0, (s.size.height - f.height) * 0.6);
            window.setFrameOrigin(NSPoint::new((s.origin.x + x).floor(), (s.origin.y + y.max(0.0)).floor()));
        }
        None => window.center(),
    }
    // The buttons are made anew: Tab finds those there are now.
    window.setAutorecalculatesKeyViewLoop(true);

    let scroll = NSTextView::scrollableTextView(mtm);
    let text: Retained<NSTextView> =
        scroll.documentView().and_then(|v| v.downcast().ok()).expect("scrollableTextView has a text view");
    text.setEditable(false);
    text.setSelectable(true);
    text.setDrawsBackground(false);
    scroll.setDrawsBackground(false);
    text.setTextContainerInset(NSSize::new(SIDE - 5.0, 18.0));
    scroll.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );

    let status = label(mtm, "", &NSFont::systemFontOfSize(13.0), &NSColor::secondaryLabelColor());
    status.setAlignment(NSTextAlignment::Center);
    status.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewMinYMargin
            | NSAutoresizingMaskOptions::ViewMaxYMargin,
    );
    if let Some(content) = window.contentView() {
        content.addSubview(&scroll);
        content.addSubview(&status);
    }
    window.makeFirstResponder(Some(&text));
    VIEWS.with(|v| *v.borrow_mut() = Some(Views { window, scroll, text, status }));
}

/// A text that wraps and can be selected.
fn label(mtm: MainThreadMarker, text: &str, font: &NSFont, color: &NSColor) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(font));
    l.setTextColor(Some(color));
    l
}

/// The window in the colours of the theme; its title bar is of one piece with it.
fn paint() {
    let theme = SHOWN.with(|s| s.borrow().theme);
    let (Some(v), Some(t)) = (views(), theme) else { return };
    // SAFETY: constants of AppKit.
    let name = unsafe { if t.dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    v.window.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    v.window.setTitlebarAppearsTransparent(true);
    v.window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::Line);
    v.window.setBackgroundColor(Some(&Colors::of(theme).ground));
}

/// The text, or the status in its place. `new`: from its beginning; the same text in other colours
/// stays where it was scrolled to.
fn fill(new: bool) {
    let (text, status, colors) = SHOWN.with(|s| {
        let s = s.borrow();
        (s.text.clone(), s.status.clone(), Colors::of(s.theme))
    });
    let Some(v) = views() else { return };
    // SAFETY: the text storage of a text view on the main thread.
    if let Some(storage) = unsafe { v.text.textStorage() } {
        storage.setAttributedString(&drawn(&text, &colors));
    }
    // SAFETY: the names are constants of AppKit, the values of the types they expect.
    unsafe {
        let line = NSNumber::new_isize(NSUnderlineStyle::Single.0);
        let values: [&AnyObject; 2] = [&colors.link, &line];
        let names = [NSForegroundColorAttributeName, NSUnderlineStyleAttributeName];
        v.text.setLinkTextAttributes(Some(&NSDictionary::from_slices(&names, &values)));
    }
    if new {
        v.text.scrollRangeToVisible(NSRange::new(0, 0));
    }
    v.status.setTextColor(Some(&colors.quiet));
    v.status.setStringValue(&NSString::from_str(&status));
    v.status.setHidden(status.is_empty());
    v.scroll.setHidden(!status.is_empty());
    keyboard_to_text();
}

/// Page Down and Cmd+A are of the text: it has the keyboard unless a button does. Hidden, or after
/// Tab with nowhere to go, it has lost it to the window.
fn keyboard_to_text() {
    let Some(v) = views() else { return };
    if !v.scroll.isHidden() && v.window.firstResponder().is_none_or(|r| r.downcast::<Window>().is_ok()) {
        v.window.makeFirstResponder(Some(&v.text));
    }
}

/// The title, the header and the bottom, and the room they leave to the text.
fn around(mtm: MainThreadMarker) {
    let Some(views) = views() else { return };
    UNSETTLED.with(|u| u.set(false));
    let Some(size) = views.window.contentView().map(|c| c.bounds().size) else { return };
    let (parts, title) = SHOWN.with(|s| {
        let s = s.borrow();
        let (header, note, link) = (s.header.clone(), s.note.clone(), s.link.clone());
        (Parts { header, note, link, buttons: s.buttons.clone(), theme: s.theme, size }, s.title.clone())
    });
    views.window.setTitle(&NSString::from_str(&title));
    if PARTS.with(|p| p.borrow().as_ref() != Some(&parts)) {
        lay_out(mtm, &views, &parts);
        PARTS.with(|p| p.replace(Some(parts)));
    }
    let room = views.scroll.frame();
    let wide = size.width - 2.0 * SIDE;
    let h = views.status.sizeThatFits(NSSize::new(wide, f64::MAX)).height.ceil();
    let y = room.origin.y + ((room.size.height - h) / 2.0).floor();
    views.status.setFrame(NSRect::new(NSPoint::new(SIDE, y), NSSize::new(wide, h)));
}

/// What was said about the bottom is laid out.
fn settle() {
    if UNSETTLED.with(Cell::get)
        && let Some(mtm) = MainThreadMarker::new()
    {
        around(mtm);
        #[cfg(debug_assertions)]
        debug::snapshot();
    }
}

fn lay_out(mtm: MainThreadMarker, views: &Views, s: &Parts) {
    let mut made: Vec<Retained<NSView>> = Vec::new();
    let mut places: Vec<(String, NSRect, Instant)> = Vec::new();
    for v in AROUND.with(|a| a.take()) {
        v.removeFromSuperview();
    }
    let colors = Colors::of(s.theme);
    let Some(content) = views.window.contentView() else { return };
    let size = s.size;
    {
        let mut top = size.height;
        let mut add = |view: &NSView, mask: NSAutoresizingMaskOptions| {
            view.setAutoresizingMask(mask);
            content.addSubview(view);
            made.push(view.retain());
        };
        let wide = NSAutoresizingMaskOptions::ViewWidthSizable;
        let heads = [
            (&s.header, NSFont::systemFontOfSize_weight(20.0, bold()), &colors.text, 18.0),
            (&s.note, NSFont::systemFontOfSize(13.0), &colors.quiet, if s.header.is_empty() { 18.0 } else { 4.0 }),
        ];
        let headed = heads.iter().any(|h| !h.0.is_empty());
        for (text, font, color, gap) in heads {
            if text.is_empty() {
                continue;
            }
            let l = label(mtm, text, &font, color);
            let room = size.width - 2.0 * SIDE;
            l.setPreferredMaxLayoutWidth(room);
            let h = l.sizeThatFits(NSSize::new(room, f64::MAX)).height.ceil();
            top -= gap + h;
            l.setFrame(NSRect::new(NSPoint::new(SIDE - INSET, top), NSSize::new(room, h)));
            add(&l, wide | NSAutoresizingMaskOptions::ViewMinYMargin);
        }
        if headed {
            top -= 12.0;
            let line = rule(mtm, top, size.width);
            add(&line, wide | NSAutoresizingMaskOptions::ViewMinYMargin);
        }
        let mut bottom = 0.0;
        if s.link.is_some() || !s.buttons.is_empty() {
            bottom = BOTTOM;
            let line = rule(mtm, BOTTOM, size.width);
            add(&line, wide);
            let target = target(mtm);
            let mut right = size.width - 14.0;
            for (i, Button { id, label: name, main }) in s.buttons.iter().enumerate().rev() {
                // SAFETY: `pressed:` takes the button, as an action does.
                let b = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str(name),
                        Some(&target),
                        Some(sel!(pressed:)),
                        mtm,
                    )
                };
                b.setBezelStyle(NSBezelStyle::Push);
                b.setTag(i as isize);
                if *main {
                    b.setKeyEquivalent(&NSString::from_str("\r"));
                }
                b.sizeToFit();
                let (w, h) = (b.frame().size.width.max(84.0), b.frame().size.height);
                right -= w;
                let place = NSRect::new(NSPoint::new(right, ((BOTTOM - h) / 2.0).floor()), NSSize::new(w, h));
                let seen = NSRect::new(NSPoint::new(size.width - right, place.origin.y), place.size);
                let since = PLACES.with(|p| p.borrow().iter().find(|p| p.0 == *id && p.1 == seen).map(|p| p.2));
                places.push((id.clone(), seen, since.unwrap_or_else(Instant::now)));
                b.setFrame(place);
                right -= 6.0;
                add(&b, NSAutoresizingMaskOptions::ViewMinXMargin);
            }
            if let Some((_, name)) = &s.link {
                // SAFETY: as above.
                let b = unsafe {
                    NSButton::buttonWithTitle_target_action(
                        &NSString::from_str(&format!("{name} ↗")),
                        Some(&target),
                        Some(sel!(opened:)),
                        mtm,
                    )
                };
                b.setBordered(false);
                b.setContentTintColor(Some(&colors.link));
                b.sizeToFit();
                let h = b.frame().size.height;
                let room = right - SIDE - 6.0;
                let w = b.frame().size.width.min(room.max(0.0));
                b.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                b.setHidden(room < 60.0);
                b.setFrame(NSRect::new(NSPoint::new(SIDE - INSET, ((BOTTOM - h) / 2.0).floor()), NSSize::new(w, h)));
                add(&b, NSAutoresizingMaskOptions::ViewMaxXMargin);
            }
        }
        let room = NSRect::new(NSPoint::new(0.0, bottom), NSSize::new(size.width, (top - bottom).max(0.0)));
        views.scroll.setFrame(room);
    }
    PLACES.with(|p| p.replace(places));
    AROUND.with(|a| a.replace(made));
    // A button that had the keyboard is another one now.
    keyboard_to_text();
}

fn rule(mtm: MainThreadMarker, y: f64, width: f64) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(NSBox::alloc(mtm), NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, 1.0)));
    b.setBoxType(NSBoxType::Separator);
    b
}

fn bold() -> f64 {
    // SAFETY: a constant of AppKit.
    unsafe { NSFontWeightSemibold }
}

/// The markup as AppKit draws it.
fn drawn(text: &str, colors: &Colors) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    for (i, line) in markup::parse(text).iter().enumerate() {
        let style = NSMutableParagraphStyle::new();
        style.setLineSpacing(2.0);
        let (mut size, mut heavy, mut color) = (13.0, false, &colors.text);
        let mut mark = String::new();
        match line.block {
            Block::Heading(n @ 1..=2) => {
                // Of a heading with a bold part only that part is large and bold: a version and its date.
                (size, heavy) = (if n == 1 { 20.0 } else { 18.0 }, !line.spans.iter().any(|s| s.bold));
                style.setParagraphSpacingBefore(if i == 0 { 0.0 } else { 20.0 });
                style.setParagraphSpacing(4.0);
            }
            Block::Heading(_) => {
                (size, heavy, color) = (11.0, true, &colors.quiet);
                style.setParagraphSpacingBefore(10.0);
                style.setParagraphSpacing(5.0);
            }
            Block::Item(depth) => {
                let left = 16.0 * f64::from(depth);
                mark = "•\t".into();
                // SAFETY: an empty dictionary of options.
                let tab = unsafe {
                    NSTextTab::initWithTextAlignment_location_options(
                        NSTextTab::alloc(),
                        NSTextAlignment::Left,
                        left + 16.0,
                        &NSDictionary::new(),
                    )
                };
                style.setTabStops(Some(&NSArray::from_retained_slice(&[tab])));
                style.setFirstLineHeadIndent(left);
                style.setHeadIndent(left + 16.0);
                style.setParagraphSpacing(7.0);
            }
            Block::Paragraph => style.setParagraphSpacing(8.0),
        }
        let heading = matches!(line.block, Block::Heading(1..=2));
        let put = |text: &str, span: &markup::Span| {
            let strong = span.bold || heavy;
            let light = heading && !strong;
            let size = if light { 13.0 } else { size };
            let font = if span.code {
                // SAFETY: a constant of AppKit.
                NSFont::monospacedSystemFontOfSize_weight(size - 1.0, unsafe { NSFontWeightRegular })
            } else if strong {
                NSFont::systemFontOfSize_weight(size, bold())
            } else {
                NSFont::systemFontOfSize(size)
            };
            let color = if light { &colors.quiet } else { color };
            let piece = NSMutableAttributedString::from_nsstring(&NSString::from_str(text));
            let all = NSRange::new(0, piece.length());
            // SAFETY: the names are constants of AppKit and every value has the type its name
            // expects (NSFont, NSColor, NSParagraphStyle, NSURL); the range is the whole piece.
            unsafe {
                piece.addAttribute_value_range(NSFontAttributeName, &font, all);
                piece.addAttribute_value_range(NSForegroundColorAttributeName, color, all);
                piece.addAttribute_value_range(NSParagraphStyleAttributeName, &style, all);
                if span.code {
                    let ground = colors.text.colorWithAlphaComponent(0.1);
                    piece.addAttribute_value_range(NSBackgroundColorAttributeName, &ground, all);
                }
                if let Some(url) = span.link.as_ref().and_then(|u| NSURL::URLWithString(&NSString::from_str(u))) {
                    piece.addAttribute_value_range(NSLinkAttributeName, &url, all);
                }
            }
            out.appendAttributedString(&piece);
        };
        let plain = markup::Span::default();
        if !mark.is_empty() {
            put(&mark, &plain);
        }
        for s in &line.spans {
            put(&s.text, s);
        }
        put("\n", &plain);
    }
    let _: &NSAttributedString = &out;
    out
}

/// What the tests and a look by eye need; not in a release.
#[cfg(debug_assertions)]
mod debug {
    use super::{AROUND, Cell, NSApplication, NSTextView, views};
    use objc2_app_kit::{
        NSAppearance, NSAppearanceNameDarkAqua, NSBitmapImageFileType, NSButton, NSEvent, NSEventModifierFlags,
        NSEventType, NSView,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

    /// The link or the button of this name, as a click presses it; "once A, B": A as soon as it
    /// takes a press, and B right after it; "esc" and "return": the key, in the window; "keyboard":
    /// who has it; "narrow": its edge is dragged; "tall": it opens taller than the screen.
    pub fn press(name: &str) {
        if let Some(names) = name.strip_prefix("once ") {
            return once(names.to_string());
        }
        let mark = name.strip_prefix("mark ");
        let name = mark.unwrap_or(name);
        let found = views().map(|v| {
            let around = AROUND.with(|a| a.borrow().clone());
            let buttons = around.iter().filter_map(|b| b.clone().downcast::<NSButton>().ok());
            let button = buttons.into_iter().find(|b| b.title().to_string().trim_end_matches(" ↗") == name);
            (v.window, button)
        });
        // Not inside the borrow: a press may come back here.
        match found {
            Some((_, Some(b))) if mark.is_some() => {
                let f = b.frame();
                SPOT.with(|s| {
                    s.set(NSPoint::new(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0));
                });
            }
            // SAFETY: the action of a button, on the main thread.
            Some((_, Some(b))) => unsafe { b.performClick(None) },
            Some((w, None)) if name == "esc" => key(&w, 53, "\u{1b}"),
            Some((w, None)) if name == "return" => key(&w, 36, "\r"),
            Some(_) if name == "ready" => say("ready"),
            Some((w, None)) if name == "tab" => key(&w, 48, "\t"),
            Some((w, None)) if name == "keyboard" => {
                let text = w.firstResponder().is_some_and(|r| r.downcast::<NSTextView>().is_ok());
                say(if text { "in the text" } else { "in the window" });
            }
            Some((w, None)) if name == "tall" => {
                w.orderOut(None);
                w.setContentSize(NSSize::new(super::WIDTH, 5000.0));
                if let Some(mtm) = objc2::MainThreadMarker::new() {
                    super::to_front(mtm);
                }
                say(if fits() && w.isVisible() { "fits" } else { "does not fit" });
            }
            Some((w, None)) if name == "narrow" => {
                w.setContentSize(NSSize::new(super::NARROW, 360.0));
                snapshot();
                say(if fits() { "fits" } else { "does not fit" });
            }
            Some(_) if name == "click" => {
                mouse(NSEventType::LeftMouseDown);
                mouse(NSEventType::LeftMouseUp);
            }
            // For 0.4 s; what is said meanwhile is heard.
            Some(_) if name == "hold" => {
                mouse(NSEventType::LeftMouseDown);
                if let Ok(t) = dispatch2::DispatchTime::try_from(super::Duration::from_millis(400)) {
                    let _ = dispatch2::DispatchQueue::main().after(t, || mouse(NSEventType::LeftMouseUp));
                }
            }
            _ => eprintln!("no button {name}"),
        }
    }

    fn once(names: String) {
        let first = names.split(", ").next().unwrap_or_default();
        let id = super::SHOWN.with(|s| s.borrow().buttons.iter().find(|b| b.label == first).map(|b| b.id.clone()));
        match id.and_then(|id| super::too_new(&id)) {
            None => eprintln!("no button {first}"),
            Some(super::Duration::ZERO) => names.split(", ").for_each(press),
            Some(left) => {
                if let Ok(t) = dispatch2::DispatchTime::try_from(left) {
                    let _ = dispatch2::DispatchQueue::main().after(t, move || once(names));
                }
            }
        }
    }

    thread_local! {
        static SPOT: Cell<NSPoint> = const { Cell::new(NSPoint::new(0.0, 0.0)) };
    }

    /// The mouse at the spot marked before, the way its events come from the system.
    fn mouse(kind: NSEventType) {
        let (Some(v), Some(mtm)) = (views(), objc2::MainThreadMarker::new()) else { return };
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, SPOT.with(Cell::get), NSEventModifierFlags::empty(), 0.0, v.window.windowNumber(), None, 0, 1, 1.0,
        );
        if let Some(e) = event {
            NSApplication::sharedApplication(mtm).postEvent_atStart(&e, false);
        }
    }

    fn say(what: &str) {
        crate::tell(&ferma_text::Told::Pressed(what.into()));
    }

    /// The key, as the system hands it to the window.
    fn key(w: &super::Window, code: u16, chars: &str) {
        let chars = NSString::from_str(chars);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::new(0.0, 0.0), NSEventModifierFlags::empty(), 0.0, w.windowNumber(), None, &chars, &chars, false, code,
        );
        if let Some(e) = event {
            w.sendEvent(&e);
        }
    }

    /// Nothing lies over another, and no text of the header is cut off.
    fn fits() -> bool {
        {
            let around = AROUND.with(|a| a.borrow().clone());
            let seen: Vec<_> = around.iter().filter(|b| !b.isHidden()).map(|b| b.frame()).collect();
            let over = |a: &NSRect, b: &NSRect| {
                a.origin.x < b.origin.x + b.size.width
                    && b.origin.x < a.origin.x + a.size.width
                    && a.origin.y < b.origin.y + b.size.height
                    && b.origin.y < a.origin.y + a.size.height
            };
            let apart = seen.iter().enumerate().all(|(i, a)| seen[i + 1..].iter().all(|b| !over(a, b)));
            let labels = around.iter().filter_map(|b| b.clone().downcast::<super::NSTextField>().ok());
            apart
                && labels.into_iter().all(|l| {
                    let f = l.frame().size;
                    l.sizeThatFits(NSSize::new(f.width, f64::MAX)).height <= f.height + 1.0
                })
        }
    }

    /// FERMA_DEBUG_APPEARANCE=dark, as with `ferma`: not what the system has.
    pub fn appearance(app: &NSApplication) {
        if std::env::var("FERMA_DEBUG_APPEARANCE").is_ok_and(|a| a == "dark") {
            // SAFETY: a constant of AppKit.
            app.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
        }
    }

    /// FERMA_TEXT_SNAPSHOT: the window as it is now, with its title bar.
    pub fn snapshot() {
        let Some(path) = std::env::var_os("FERMA_TEXT_SNAPSHOT") else { return };
        {
            let Some(v) = views() else { return };
            v.window.displayIfNeeded();
            // SAFETY: the view above the content is the frame of the window, alive as long as it.
            let frame: Option<objc2::rc::Retained<NSView>> =
                v.window.contentView().and_then(|c| unsafe { c.superview() });
            let Some(frame) = frame else { return };
            let Some(rep) = frame.bitmapImageRepForCachingDisplayInRect(frame.bounds()) else { return };
            frame.cacheDisplayInRect_toBitmapImageRep(frame.bounds(), &rep);
            // SAFETY: no properties.
            let png =
                unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
            if let Some(png) = png {
                png.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true);
            }
        }
    }
}
