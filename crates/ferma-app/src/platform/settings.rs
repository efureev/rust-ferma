//! The settings window (FR-CFG-6): Ferma → Settings… (Cmd+,). Controls grouped in
//! panes edit the settings file through [`ferma_config::save`]; the file stays the
//! source of truth (FR-CFG-1), and the window is built when opened and dropped when
//! closed, so it costs nothing the rest of the time.
#![allow(non_snake_case)]

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSBitmapImageFileType, NSBox, NSBoxType, NSButton, NSColor, NSColorSpace,
    NSColorWell, NSControl, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSMenuItem, NSPopUpButton,
    NSResponder, NSSegmentSwitchTracking, NSSegmentedControl, NSStepper, NSTabView, NSTabViewItem, NSTabViewType,
    NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{NSDictionary, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};

use crate::theme::Theme;
use ferma_config::themes::ThemeEntry;
use ferma_config::{ClipboardNotice, Config, Edge, NewDir, OnScreen, OptionAsMeta, ThemeName};

use super::app;
use super::key_field::KeyField;
use crate::quick::sign;

/// Panes in the order of their tabs.
pub const PANES: [&str; 6] = ["Appearance", "Colors", "Keyboard", "Shell", "History", "Notifications"];

const WIDTH: f64 = 600.0;
const HEIGHT: f64 = 574.0;
const LABEL_W: f64 = 210.0;
const CONTROL_X: f64 = 236.0;
const ROW: f64 = 34.0;

define_class!(
    // SAFETY: NSView has no subclassing requirements; only isFlipped is overridden.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaSettingsPane"]
    struct Pane;

    impl Pane {
        // Rows are laid out from the top.
        #[unsafe(method(isFlipped))]
        fn isFlipped(&self) -> bool {
            true
        }
    }
);

impl Pane {
    fn new(mtm: MainThreadMarker) -> Retained<Pane> {
        let this = Self::alloc(mtm).set_ivars(());
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH - 40.0, HEIGHT - 120.0));
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

define_class!(
    // SAFETY: NSWindow has no subclassing requirements; Window does not implement Drop.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaSettingsWindow"]
    struct Window;

    impl Window {
        /// FR-CFG-6: Esc that nothing in the window took: not a list, a sheet or the shortcut field.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, sender: Option<&AnyObject>) {
            self.performClose(sender);
        }
    }
);

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FermaSettingsTarget"]
    struct Target;

    // SAFETY: NSObject already conforms to NSObjectProtocol; nothing is overridden.
    unsafe impl NSObjectProtocol for Target {}

    // SAFETY: the selector and argument type of the protocol method; main thread only.
    unsafe impl NSWindowDelegate for Target {
        #[unsafe(method(windowWillClose:))]
        fn windowWillClose(&self, _n: &NSNotification) {
            app::later_settings(|a| a.settings_closed());
        }

        /// The shortcut field waits only while the window has the keyboard.
        #[unsafe(method(windowDidResignKey:))]
        fn windowDidResignKey(&self, _n: &NSNotification) {
            app::later_settings(|a| a.settings_keys_stop());
        }
    }

    impl Target {
        /// Any control: the window reads all of them and saves what changed.
        #[unsafe(method(changed:))]
        fn changed(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_edited());
        }

        /// The pane switcher above the panes.
        #[unsafe(method(pane:))]
        fn pane(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_pane());
        }

        /// The stepper next to the font size.
        #[unsafe(method(stepped:))]
        fn stepped(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_stepped());
        }

        #[unsafe(method(themeColors:))]
        fn themeColors(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_theme_colors());
        }

        #[unsafe(method(importTheme:))]
        fn importTheme(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_import_theme());
        }

        /// New Tabs Open In and New Windows Open In (FR-TAB-14).
        #[unsafe(method(tabDir:))]
        fn tabDir(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_new_dir(false));
        }

        #[unsafe(method(windowDir:))]
        fn windowDir(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_new_dir(true));
        }

        #[unsafe(method(openFile:))]
        fn openFile(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_open_file());
        }

        /// Cmd+W reaches the window delegate when this window is key.
        #[unsafe(method(closeTab:))]
        fn closeTab(&self, _sender: Option<&AnyObject>) {
            app::later_settings(|a| a.settings_close());
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Target> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// FR-WIN-11: the quick terminal, in the Keyboard pane.
struct Quick {
    enabled: Retained<NSButton>,
    shortcut: Retained<KeyField>,
    hint: Retained<NSTextField>,
    note: Retained<NSTextField>,
    edge: Retained<NSPopUpButton>,
    width: Retained<NSTextField>,
    height: Retained<NSTextField>,
    screen: Retained<NSPopUpButton>,
    keep_open: Retained<NSButton>,
}

impl Quick {
    fn new(r: &mut Rows<'_>) -> Quick {
        r.line();
        let enabled = r.checkbox("Quick Terminal:", "Open from any app with a shortcut");
        if let Some(l) = r.last_label.as_ref() {
            l.setFont(Some(&NSFont::boldSystemFontOfSize(NSFont::systemFontSize())));
        }
        r.label("Shortcut:");
        let frame = NSRect::new(NSPoint::new(CONTROL_X, r.y), NSSize::new(110.0, 24.0));
        let shortcut = KeyField::new(r.mtm, frame);
        r.pane.addSubview(&shortcut);
        let hint = NSTextField::labelWithString(&NSString::new(), r.mtm);
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let x = CONTROL_X + 120.0;
        hint.setFrame(NSRect::new(NSPoint::new(x, r.y + 3.0), NSSize::new(WIDTH - x - 40.0, 20.0)));
        r.pane.addSubview(&hint);
        r.y += ROW;
        let note = r.note(BELOW_ESC_NOTE);
        r.y += 2.0;
        let edge = r.popup("Opens from:", &["Top edge", "Bottom edge", "Left edge", "Right edge"]);
        let width = r.field("Width:", 44.0, "% of the screen");
        let height = r.field("Height:", 44.0, "% of the screen");
        let screen = r.popup("Opens on:", &["Screen with the pointer", "Screen with the keyboard"]);
        let keep_open = r.checkbox("", "Keep open when it loses the keyboard");
        r.note("Programs in it go on while it is hidden. Esc goes to the program; the shortcut hides the window.");
        Quick { enabled, shortcut, hint, note, edge, width, height, screen, keep_open }
    }

    fn show(&self, c: &Config) {
        let q = &c.quick;
        set_on(&self.enabled, q.enabled);
        self.shortcut.show(sign(&q.shortcut, super::hotkey::keyboard()));
        let below = q.shortcut.key == ferma_config::BELOW_ESC;
        self.tell(super::app::quick::refused(), if below { BELOW_ESC_NOTE } else { "" });
        self.edge.selectItemAtIndex(Edge::ALL.iter().position(|e| *e == q.edge).unwrap_or(0) as isize);
        let (w, h) = if lies(q.edge) { (q.length, q.depth) } else { (q.depth, q.length) };
        self.width.setStringValue(&NSString::from_str(&w.to_string()));
        self.height.setStringValue(&NSString::from_str(&h.to_string()));
        self.screen.selectItemAtIndex(isize::from(q.screen == OnScreen::Keyboard));
        set_on(&self.keep_open, q.keep_open);
        self.waits_told();
    }

    /// The line under the shortcut: why it does not work, or where its key is.
    fn tell(&self, refused: Option<String>, else_: &str) {
        let color = if refused.is_some() { NSColor::systemRedColor() } else { NSColor::secondaryLabelColor() };
        self.note.setTextColor(Some(&color));
        self.note.setStringValue(&NSString::from_str(refused.as_deref().unwrap_or(else_)));
    }

    fn waits_told(&self) {
        let hint = if self.shortcut.waits() { "Esc keeps the old one" } else { "Click, then press new keys" };
        self.hint.setStringValue(&NSString::from_str(hint));
    }

    /// What the controls say; the widths are read as they were shown, by the edge before.
    fn read(&self, c: &mut Config, bad: &mut Vec<&'static str>) {
        let was = lies(c.quick.edge);
        c.quick.enabled = on(&self.enabled);
        c.quick.keep_open = on(&self.keep_open);
        c.quick.edge = Edge::ALL[usize::try_from(self.edge.indexOfSelectedItem()).unwrap_or(0).min(3)];
        let keyboard = self.screen.indexOfSelectedItem() == 1;
        c.quick.screen = if keyboard { OnScreen::Keyboard } else { OnScreen::Pointer };
        let (length, depth) = if was { (&self.width, &self.height) } else { (&self.height, &self.width) };
        for (field, key) in [(length, "quick_terminal.length"), (depth, "quick_terminal.depth")] {
            let text = ferma_config::number_text(&text_of(field)).unwrap_or_default();
            match ferma_config::with_value(c, key, &text) {
                Some(next) => *c = next,
                None => bad.push(key),
            }
        }
    }
}

const BELOW_ESC_NOTE: &str = "The key below Esc, in any keyboard layout.";

/// At a horizontal edge its length is its width.
fn lies(e: Edge) -> bool {
    matches!(e, Edge::Top | Edge::Bottom)
}

struct Wells {
    foreground: Retained<NSColorWell>,
    background: Retained<NSColorWell>,
    cursor: Retained<NSColorWell>,
    selection: Retained<NSColorWell>,
    palette: Vec<Retained<NSColorWell>>,
}

pub struct SettingsWindow {
    window: Retained<NSWindow>,
    tabs: Retained<NSTabView>,
    switcher: Retained<NSSegmentedControl>,
    _target: Retained<Target>,
    theme: Retained<NSPopUpButton>,
    /// The themes the theme list shows, in its order; "Match System" comes after them.
    themes: Vec<ThemeEntry>,
    font: Retained<NSPopUpButton>,
    fonts: Vec<String>,
    /// The system appearance is dark: colour wells show the colours in force.
    pub system_dark: bool,
    /// A font from the file that the list of monospaced fonts lacks, added to it.
    extra_font: Option<String>,
    font_size: Retained<NSTextField>,
    stepper: Retained<NSStepper>,
    blink: Retained<NSButton>,
    /// FR-WIN-6.
    status_line: Retained<NSButton>,
    wells: Wells,
    meta: Retained<NSPopUpButton>,
    quick: Quick,
    command: Retained<NSTextField>,
    /// FR-TAB-14: New Tabs Open In, New Windows Open In.
    tab_dir: Retained<NSPopUpButton>,
    window_dir: Retained<NSPopUpButton>,
    /// The folders of one's own of the two lists, as the file writes them: one stays in its
    /// list while the window is open, also after another choice.
    custom_dirs: std::cell::RefCell<[Option<String>; 2]>,
    editor: Retained<NSTextField>,
    kill_grace: Retained<NSTextField>,
    idle_after: Retained<NSTextField>,
    hot_rows: Retained<NSTextField>,
    warm_mb: Retained<NSTextField>,
    warm_total_mb: Retained<NSTextField>,
    disk: Retained<NSButton>,
    cold_mb: Retained<NSTextField>,
    cold_total_mb: Retained<NSTextField>,
    /// FR-HIS-9: how many tabs are pinned and what they take on disk.
    pinned_room: Retained<NSTextField>,
    notifications: Retained<NSButton>,
    notify_interval: Retained<NSTextField>,
    bell_sound: Retained<NSButton>,
    clipboard: Retained<NSPopUpButton>,
    menu_bar_icon: Retained<NSButton>,
    shell_integration: Retained<NSButton>,
}

/// Builds rows of one pane.
struct Rows<'a> {
    mtm: MainThreadMarker,
    pane: Retained<Pane>,
    target: &'a Target,
    y: f64,
    last_label: Option<Retained<NSTextField>>,
}

impl Rows<'_> {
    fn label(&mut self, text: &str) {
        let l = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        l.setAlignment(NSTextAlignment::Right);
        l.setFrame(NSRect::new(NSPoint::new(10.0, self.y + 3.0), NSSize::new(LABEL_W, 20.0)));
        self.pane.addSubview(&l);
        self.last_label = Some(l);
    }

    /// A line across the pane, between two groups of settings.
    fn line(&mut self) {
        let b = NSBox::new(self.mtm);
        b.setBoxType(NSBoxType::Separator);
        b.setFrame(NSRect::new(NSPoint::new(20.0, self.y + 4.0), NSSize::new(WIDTH - 84.0, 1.0)));
        self.pane.addSubview(&b);
        self.y += 18.0;
    }

    /// A value that is only shown, in the place of a control.
    fn value(&mut self, label: &str) -> Retained<NSTextField> {
        self.label(label);
        let v = NSTextField::labelWithString(&NSString::from_str("…"), self.mtm);
        v.setFrame(NSRect::new(NSPoint::new(CONTROL_X, self.y + 2.0), NSSize::new(WIDTH - CONTROL_X - 60.0, 18.0)));
        self.pane.addSubview(&v);
        self.y += ROW;
        v
    }

    /// A grey line under the last control, for what the setting does.
    fn note(&mut self, text: &str) -> Retained<NSTextField> {
        let l = NSTextField::wrappingLabelWithString(&NSString::from_str(text), self.mtm);
        l.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        l.setTextColor(Some(&NSColor::secondaryLabelColor()));
        // As tall as its lines: a fixed two-line height cut longer notes off.
        let width = WIDTH - CONTROL_X - 60.0;
        l.setPreferredMaxLayoutWidth(width);
        let height = l.fittingSize().height.max(30.0);
        l.setFrame(NSRect::new(NSPoint::new(CONTROL_X, self.y - 6.0), NSSize::new(width, height)));
        self.pane.addSubview(&l);
        self.y += height - 4.0;
        l
    }

    fn wire(&self, control: &NSControl, action: Sel) {
        // SAFETY: the target outlives the controls: the settings window keeps both.
        unsafe {
            control.setTarget(Some(self.target));
            control.setAction(Some(action));
        }
    }

    fn popup(&mut self, label: &str, items: &[&str]) -> Retained<NSPopUpButton> {
        self.label(label);
        let frame = NSRect::new(NSPoint::new(CONTROL_X, self.y), NSSize::new(220.0, 26.0));
        let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), frame, false);
        for i in items {
            p.addItemWithTitle(&NSString::from_str(i));
        }
        p.setAccessibilityLabel(Some(&NSString::from_str(label.trim_end_matches(':'))));
        self.wire(&p, sel!(changed:));
        self.pane.addSubview(&p);
        self.y += ROW;
        p
    }

    fn field(&mut self, label: &str, width: f64, unit: &str) -> Retained<NSTextField> {
        self.label(label);
        let f = NSTextField::textFieldWithString(&NSString::new(), self.mtm);
        f.setFrame(NSRect::new(NSPoint::new(CONTROL_X, self.y), NSSize::new(width, 24.0)));
        if let Some(cell) = f.cell() {
            // Tab and a click elsewhere apply the value too, not only Return.
            cell.setSendsActionOnEndEditing(true);
        }
        // VoiceOver reads the label and the unit, not a bare number.
        let name = format!("{} {unit}", label.trim_end_matches(':'));
        f.setAccessibilityLabel(Some(&NSString::from_str(name.trim())));
        self.wire(&f, sel!(changed:));
        self.pane.addSubview(&f);
        if !unit.is_empty() {
            let u = NSTextField::labelWithString(&NSString::from_str(unit), self.mtm);
            u.setFrame(NSRect::new(NSPoint::new(CONTROL_X + width + 8.0, self.y + 3.0), NSSize::new(200.0, 20.0)));
            self.pane.addSubview(&u);
        }
        self.y += ROW;
        f
    }

    fn checkbox(&mut self, label: &str, title: &str) -> Retained<NSButton> {
        self.label(label);
        // SAFETY: the target outlives the button (see wire).
        let b = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(title),
                Some(self.target),
                Some(sel!(changed:)),
                self.mtm,
            )
        };
        b.setFrame(NSRect::new(NSPoint::new(CONTROL_X, self.y + 2.0), NSSize::new(WIDTH - CONTROL_X - 40.0, 22.0)));
        self.pane.addSubview(&b);
        self.y += ROW;
        b
    }

    fn well(&mut self, x: f64, w: f64, name: &str) -> Retained<NSColorWell> {
        let well = NSColorWell::new(self.mtm);
        well.setAccessibilityLabel(Some(&NSString::from_str(name)));
        well.setFrame(NSRect::new(NSPoint::new(x, self.y), NSSize::new(w, 24.0)));
        // One save per chosen colour, not one per step of a drag in the colour panel.
        well.setContinuous(false);
        self.wire(&well, sel!(changed:));
        self.pane.addSubview(&well);
        well
    }

    fn color(&mut self, label: &str) -> Retained<NSColorWell> {
        self.label(label);
        let w = self.well(CONTROL_X, 52.0, label.trim_end_matches(':'));
        self.y += ROW;
        w
    }

    fn palette_row(&mut self, label: &str, first: usize) -> Vec<Retained<NSColorWell>> {
        const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
        self.label(label);
        let bright = if first == 8 { "bright " } else { "" };
        let wells = (0..8)
            .map(|i| {
                self.well(CONTROL_X + i as f64 * 38.0, 32.0, &format!("Color {}, {bright}{}", first + i, NAMES[i]))
            })
            .collect();
        self.y += ROW;
        wells
    }

    fn button(&mut self, title: &str, action: Sel) {
        // SAFETY: the target outlives the button (see wire).
        let b = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(self.target),
                Some(action),
                self.mtm,
            )
        };
        b.setFrame(NSRect::new(NSPoint::new(CONTROL_X - 6.0, self.y), NSSize::new(200.0, 28.0)));
        self.pane.addSubview(&b);
        self.y += ROW;
    }
}

/// Monospaced font families installed on this Mac, sorted, with `current` among them.
fn monospaced_families(current: &str) -> Vec<String> {
    let mut out = ferma_render::monospaced_families();
    if !out.iter().any(|f| f == current) {
        out.push(current.to_string());
    }
    out.sort_by_key(|f| f.to_lowercase());
    out
}

fn ns_color(c: ferma_render::Rgba) -> Retained<NSColor> {
    let f = |v: u8| v as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(c.0[0]), f(c.0[1]), f(c.0[2]), 1.0)
}

fn rgb_of(well: &NSColorWell) -> [u8; 3] {
    let c = well.color();
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()).unwrap_or(c);
    let v = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    [v(c.redComponent()), v(c.greenComponent()), v(c.blueComponent())]
}

fn text_of(f: &NSTextField) -> String {
    f.stringValue().to_string().trim().to_string()
}

fn on(b: &NSButton) -> bool {
    b.state() == NSControlStateValueOn
}

fn set_on(b: &NSButton, value: bool) {
    b.setState(if value { NSControlStateValueOn } else { NSControlStateValueOff });
}

const CLIPS: [ClipboardNotice; 3] = [ClipboardNotice::Unexpected, ClipboardNotice::Always, ClipboardNotice::Never];
const METAS: [OptionAsMeta; 4] = [OptionAsMeta::Left, OptionAsMeta::Right, OptionAsMeta::Both, OptionAsMeta::None];

impl SettingsWindow {
    pub fn new(mtm: MainThreadMarker, config: &Config, system_dark: bool) -> SettingsWindow {
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        // SAFETY: standard initializer; the window is kept alive by SettingsWindow
        // and not released on close.
        let window = unsafe {
            let w: Retained<Window> = msg_send![
                super(Window::alloc(mtm).set_ivars(())),
                initWithContentRect: rect,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ];
            w.setReleasedWhenClosed(false);
            Retained::into_super(w)
        };
        window.setTitle(&NSString::from_str("Settings"));
        let target = Target::new(mtm);
        window.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        let content = window.contentView().expect("a window has a content view");
        let tabs = NSTabView::new(mtm);
        tabs.setTabViewType(NSTabViewType::NoTabsBezelBorder);
        tabs.setFrame(NSRect::new(NSPoint::new(12.0, 52.0), NSSize::new(WIDTH - 24.0, HEIGHT - 104.0)));
        content.addSubview(&tabs);
        let labels: Vec<Retained<NSString>> = PANES.iter().map(|p| NSString::from_str(p)).collect();
        // SAFETY: the target outlives the control: the settings window keeps both.
        let switcher = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &objc2_foundation::NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(&*target),
                Some(sel!(pane:)),
                mtm,
            )
        };
        switcher.sizeToFit();
        let sw = switcher.frame().size.width;
        switcher.setFrameOrigin(NSPoint::new(((WIDTH - sw) / 2.0).round(), HEIGHT - 40.0));
        switcher.setSelectedSegment(0);
        content.addSubview(&switcher);

        let mut panes =
            PANES.iter().map(|_| Rows { mtm, pane: Pane::new(mtm), target: &target, y: 18.0, last_label: None });
        let mut r = panes.next().unwrap();
        let theme = r.popup("Theme:", &[]);
        r.button("Import Theme…", sel!(importTheme:));
        r.note("An iTerm2 colour preset (.itermcolors) or an Alacritty theme (.toml).");
        let fonts = monospaced_families(&config.font);
        let names: Vec<&str> = fonts.iter().map(String::as_str).collect();
        let font = r.popup("Font:", &names);
        let font_size = r.field("Size:", 56.0, "");
        let stepper = NSStepper::new(mtm);
        stepper.setFrame(NSRect::new(NSPoint::new(CONTROL_X + 60.0, r.y - ROW), NSSize::new(19.0, 26.0)));
        stepper.setMinValue(6.0);
        stepper.setMaxValue(72.0);
        stepper.setIncrement(1.0);
        stepper.setAccessibilityLabel(Some(&NSString::from_str("Font size")));
        r.wire(&stepper, sel!(stepped:));
        r.pane.addSubview(&stepper);
        r.note("Cmd+= and Cmd+- change the size of this window only, until Cmd+0.");
        let blink = r.checkbox("Cursor:", "Blink while the window is focused");
        let status_line = r.checkbox("Session line:", "Folder, branch and commands under the terminal");
        let appearance = r;

        let mut r = panes.next().unwrap();
        let foreground = r.color("Text:");
        let background = r.color("Background:");
        let cursor = r.color("Cursor:");
        let selection = r.color("Selection:");
        r.y += 8.0;
        let mut palette = r.palette_row("Normal colors 0–7:", 0);
        palette.extend(r.palette_row("Bright colors 8–15:", 8));
        r.y += 8.0;
        r.button("Use Theme Colors", sel!(themeColors:));
        r.note("Colors you choose replace the theme's; this button brings the theme's back.");
        let colors = r;

        let mut r = panes.next().unwrap();
        let meta = r.popup("Option key acts as Meta:", &["Left Option", "Right Option", "Both", "None"]);
        r.note("The other Option key types special characters (for example, Option+E).");
        r.y += 12.0;
        r.label("Shortcuts:");
        r.note("Your own shortcuts go into the [keys] section of the settings file, for example \"cmd+shift+d\" = \"new_window\" (docs/settings.md in the Ferma repository).");
        r.y += 8.0;
        let quick = Quick::new(&mut r);
        let keyboard = r;

        let mut r = panes.next().unwrap();
        let command = r.field("Command for new tabs:", 300.0, "");
        command.setPlaceholderString(Some(&NSString::from_str("Login shell")));
        r.note("Empty: your login shell. Applies to new tabs.");
        let tab_dir = r.popup("New tabs open in:", &[]);
        r.wire(&tab_dir, sel!(tabDir:));
        let window_dir = r.popup("New windows open in:", &[]);
        r.wire(&window_dir, sel!(windowDir:));
        r.note("Same as Current Tab: the folder of the tab in front; over ssh, the folder ssh runs in. A folder that is gone gives your home folder.");
        let editor = r.field("Editor for paths:", 300.0, "");
        editor.setPlaceholderString(Some(&NSString::from_str("Default text editor")));
        r.note("For files without a default app that shows them; {file}, {line} and {column} are put in.");
        let kill_grace = r.field("Closing a tab waits:", 56.0, "seconds");
        r.note("Time between SIGHUP, SIGTERM and SIGKILL.");
        let idle_after = r.field("A tab is idle after:", 56.0, "seconds");
        r.note("Silence after which a tab without agent hooks counts as idle.");
        let shell_integration = r.checkbox("Shell integration:", "Mark commands for Cmd+↑ and Cmd+↓ (zsh)");
        r.note("Applies to new tabs. bash: fermactl shell-integration bash; fish 4 marks itself.");
        let shell = r;

        let mut r = panes.next().unwrap();
        let hot_rows = r.field("In memory:", 80.0, "rows above the screen");
        let warm_mb = r.field("Compressed, per tab:", 80.0, "MB");
        let warm_total_mb = r.field("Compressed, all tabs:", 80.0, "MB");
        let disk = r.checkbox("Disk:", "Keep older history on disk");
        let cold_mb = r.field("On disk, per tab:", 80.0, "MB");
        let cold_total_mb = r.field("On disk, all tabs:", 80.0, "MB");
        let pinned_room = r.value("Pinned tabs:");
        r.note("Rows, limits per tab and the disk choice apply to new tabs, the disk limit per tab also to pinned ones at once; limits for all tabs apply at once.");
        let history = r;

        let mut r = panes.next().unwrap();
        let notifications = r.checkbox("Notifications:", "Tell me when an agent waits or finishes");
        let notify_interval = r.field("At most one per tab every:", 56.0, "seconds");
        let bell_sound = r.checkbox("Bell:", "Play the alert sound");
        r.note("The tab flashes either way.");
        let clipboard = r.popup("A program copies:", &["Card when I did not ask", "Card every time", "Say nothing"]);
        r.note("Copies you make show in the session line.");
        let menu_bar_icon = r.checkbox("Menu bar:", "Show working sessions in the menu bar");
        let notify = r;

        for (rows, title) in [appearance, colors, keyboard, shell, history, notify].into_iter().zip(PANES) {
            // SAFETY: a plain tab item; a nil identifier is allowed.
            let item = unsafe { NSTabViewItem::initWithIdentifier(NSTabViewItem::alloc(), None) };
            item.setLabel(&NSString::from_str(title));
            item.setView(Some(&rows.pane));
            tabs.addTabViewItem(&item);
        }

        // SAFETY: the target outlives the button: the settings window keeps both.
        let open = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Open Settings File"),
                Some(&*target),
                Some(sel!(openFile:)),
                mtm,
            )
        };
        open.setFrame(NSRect::new(NSPoint::new(14.0, 14.0), NSSize::new(170.0, 28.0)));
        content.addSubview(&open);
        let path = NSTextField::labelWithString(&NSString::from_str(&ferma_config::path().display().to_string()), mtm);
        path.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        path.setTextColor(Some(&NSColor::secondaryLabelColor()));
        path.setSelectable(true);
        path.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingMiddle);
        path.setFrame(NSRect::new(NSPoint::new(196.0, 20.0), NSSize::new(WIDTH - 210.0, 16.0)));
        content.addSubview(&path);

        let mut w = SettingsWindow {
            window,
            tabs,
            switcher,
            _target: target,
            theme,
            themes: Vec::new(),
            font,
            fonts,
            extra_font: None,
            system_dark,
            font_size,
            stepper,
            blink,
            status_line,
            wells: Wells { foreground, background, cursor, selection, palette },
            meta,
            quick,
            command,
            tab_dir,
            window_dir,
            custom_dirs: std::cell::RefCell::new([None, None]),
            editor,
            kill_grace,
            idle_after,
            hot_rows,
            warm_mb,
            warm_total_mb,
            disk,
            cold_mb,
            cold_total_mb,
            pinned_room,
            notifications,
            notify_interval,
            bell_sound,
            clipboard,
            menu_bar_icon,
            shell_integration,
        };
        w.show_values(config);
        w.window.center();
        w
    }

    pub fn window(&self) -> &NSWindow {
        &self.window
    }

    pub fn show(&self, pane: Option<usize>) {
        if let Some(p) = pane {
            let p = p.min(PANES.len() - 1) as isize;
            self.switcher.setSelectedSegment(p);
            self.tabs.selectTabViewItemAtIndex(p);
        }
        self.window.makeKeyAndOrderFront(None);
    }

    /// FERMA_DEBUG_SETTINGS_SET: sets a control as a click would, for checks.
    pub fn debug_set(&self, name: &str, value: &str) {
        let s = NSString::from_str(value);
        match name {
            "theme" => self.theme.selectItemWithTitle(&s),
            "font" => self.font.selectItemWithTitle(&s),
            "font_size" => self.font_size.setStringValue(&s),
            "blink" => set_on(&self.blink, value == "on"),
            "status_line" => set_on(&self.status_line, value == "on"),
            "command" => self.command.setStringValue(&s),
            // "current", "home" or a folder, as if picked in the list or in its open panel.
            "new_tab_dir" | "new_window_dir" => {
                let i = usize::from(name == "new_window_dir");
                let popup = if i == 1 { &self.window_dir } else { &self.tab_dir };
                match NewDir::parse(value) {
                    Some(d) => self.fill_dir(popup, i, &d),
                    None => eprintln!("ferma: FERMA_DEBUG_SETTINGS_SET: {name} takes current, home or a path"),
                }
            }
            "quick" => set_on(&self.quick.enabled, value == "on"),
            "quick_shortcut" => self.quick.shortcut.wait(),
            "quick_keep_open" => set_on(&self.quick.keep_open, value == "on"),
            "quick_edge" => self.quick.edge.selectItemWithTitle(&s),
            "quick_width" => self.quick.width.setStringValue(&s),
            "quick_height" => self.quick.height.setStringValue(&s),
            "bell_sound" => set_on(&self.bell_sound, value == "on"),
            "clipboard_notice" => self.clipboard.selectItemAtIndex(match value {
                "always" => 1,
                "never" => 2,
                _ => 0,
            }),
            "menu_bar_icon" => set_on(&self.menu_bar_icon, value == "on"),
            "shell_integration" => set_on(&self.shell_integration, value == "on"),
            "editor" => self.editor.setStringValue(&s),
            "hot_rows" => self.hot_rows.setStringValue(&s),
            "warm_total_mb" => self.warm_total_mb.setStringValue(&s),
            "background" => {
                let n = u32::from_str_radix(value.trim_start_matches('#'), 16).unwrap_or(0);
                let rgb = ferma_render::Rgba([(n >> 16) as u8, (n >> 8) as u8, n as u8, 255]);
                self.wells.background.setColor(&ns_color(rgb));
            }
            _ => eprintln!("ferma: FERMA_DEBUG_SETTINGS_SET: no control {name}"),
        }
    }

    /// FR-HIS-9: "3 tabs, 412 MB"; fermad counts when the window opens.
    pub fn show_pinned_room(&self, tabs: u64, bytes: u64) {
        let text = match tabs {
            0 => "None".to_string(),
            1 => format!("1 tab, {}", crate::state::room_text(bytes)),
            n => format!("{n} tabs, {}", crate::state::room_text(bytes)),
        };
        self.pinned_room.setStringValue(&NSString::from_str(&text));
    }

    /// For the tests: what that line says.
    pub fn pinned_room(&self) -> String {
        self.pinned_room.stringValue().to_string()
    }

    /// The switcher picked a pane.
    pub fn switch_pane(&self) {
        self.tabs.selectTabViewItemAtIndex(self.switcher.selectedSegment());
    }

    pub fn close(&self) {
        self.window.performClose(None);
    }

    /// The theme list again: the gallery, the files of the `themes` folder (one may have
    /// come since), then "Match System". A theme in force that the list lacks (its file went
    /// or no longer reads) stays in it, so a change elsewhere in the window keeps it.
    fn fill_themes(&mut self, current: &ThemeName) {
        let mut themes = ferma_config::themes::list();
        if let ThemeName::Named(id) = current
            && !themes.iter().any(|t| t.id == *id)
        {
            themes.push(ThemeEntry { id: id.clone(), name: format!("{id} (not found)") });
        }
        if themes == self.themes {
            return;
        }
        self.theme.removeAllItems();
        for t in &themes {
            self.theme.addItemWithTitle(&NSString::from_str(&t.name));
        }
        self.theme.addItemWithTitle(&NSString::from_str("Match System"));
        self.themes = themes;
    }

    /// A folder list (FR-TAB-14): Same as Current Tab, Home Folder, the folder of one's own
    /// (the one chosen, else the one chosen before while the window is open), Choose Folder….
    fn fill_dir(&self, popup: &NSPopUpButton, which: usize, d: &NewDir) {
        if let NewDir::Path(p) = d {
            self.custom_dirs.borrow_mut()[which] = Some(p.clone());
        }
        let custom = self.custom_dirs.borrow()[which].clone();
        popup.removeAllItems();
        popup.addItemWithTitle(&NSString::from_str("Same as Current Tab"));
        popup.addItemWithTitle(&NSString::from_str("Home Folder"));
        if let Some(menu) = popup.menu() {
            menu.addItem(&NSMenuItem::separatorItem(self.window.mtm()));
        }
        if let Some(p) = &custom {
            popup.addItemWithTitle(&NSString::from_str(p));
        }
        popup.addItemWithTitle(&NSString::from_str("Choose Folder…"));
        popup.selectItemAtIndex(match d {
            NewDir::Current => 0,
            NewDir::Home => 1,
            NewDir::Path(_) => 3,
        });
    }

    /// What a folder list shows: None while Choose Folder… is picked.
    pub fn new_dir(&self, for_window: bool) -> Option<NewDir> {
        let (popup, which) = if for_window { (&self.window_dir, 1) } else { (&self.tab_dir, 0) };
        let custom = self.custom_dirs.borrow()[which].clone();
        match (popup.indexOfSelectedItem(), custom) {
            (0, _) => Some(NewDir::Current),
            (1, _) => Some(NewDir::Home),
            (3, Some(p)) => Some(NewDir::Path(p)),
            _ => None,
        }
    }

    /// Puts the settings into the controls (on open, after a save, after an outside edit).
    pub fn show_values(&mut self, c: &Config) {
        let values: std::collections::HashMap<String, Option<String>> = ferma_config::entries(c).into_iter().collect();
        let number = |key: &str| values.get(key).cloned().flatten().unwrap_or_default();
        self.fill_themes(&c.theme);
        let at = match &c.theme {
            ThemeName::System => self.themes.len(),
            t => self.themes.iter().position(|e| e.id == t.id()).unwrap_or(0),
        };
        self.theme.selectItemAtIndex(at as isize);
        // A font set in the file but missing from the list joins it, in order: the next
        // change elsewhere in the window must not put the old font back. Only the
        // latest such font stays.
        if !self.fonts.contains(&c.font) {
            if let Some(old) = self.extra_font.take()
                && let Some(at) = self.fonts.iter().position(|f| *f == old)
            {
                self.fonts.remove(at);
                self.font.removeItemAtIndex(at as isize);
            }
            let at = self.fonts.partition_point(|f| f.to_lowercase() < c.font.to_lowercase());
            self.fonts.insert(at, c.font.clone());
            self.font.insertItemWithTitle_atIndex(&NSString::from_str(&c.font), at as isize);
            self.extra_font = Some(c.font.clone());
        }
        let i = self.fonts.iter().position(|f| *f == c.font).unwrap_or(0);
        self.font.selectItemAtIndex(i as isize);
        self.font_size.setStringValue(&NSString::from_str(&number("font_size")));
        self.stepper.setDoubleValue(c.font_size as f64);
        set_on(&self.blink, c.cursor_blink);
        set_on(&self.status_line, c.status_line);
        let theme = Theme::from_config(&c.resolved(self.system_dark));
        self.wells.foreground.setColor(&ns_color(theme.foreground));
        self.wells.background.setColor(&ns_color(theme.background));
        self.wells.cursor.setColor(&ns_color(theme.cursor));
        self.wells.selection.setColor(&ns_color(theme.selection));
        for (i, w) in self.wells.palette.iter().enumerate() {
            w.setColor(&ns_color(theme.palette[i]));
        }
        self.meta.selectItemAtIndex(METAS.iter().position(|m| *m == c.option_as_meta).unwrap_or(0) as isize);
        self.quick.show(c);
        self.command.setStringValue(&NSString::from_str(&ferma_config::join_command(&c.command)));
        self.fill_dir(&self.tab_dir, 0, &c.new_tab_dir);
        self.fill_dir(&self.window_dir, 1, &c.new_window_dir);
        self.editor.setStringValue(&NSString::from_str(&c.editor));
        for (field, key) in [
            (&self.kill_grace, "session.kill_grace"),
            (&self.idle_after, "session.idle_after"),
            (&self.hot_rows, "history.hot_rows"),
            (&self.warm_mb, "history.warm_mb"),
            (&self.warm_total_mb, "history.warm_total_mb"),
            (&self.cold_mb, "history.cold_mb"),
            (&self.cold_total_mb, "history.cold_total_mb"),
            (&self.notify_interval, "notifications.min_interval"),
        ] {
            field.setStringValue(&NSString::from_str(&number(key)));
        }
        set_on(&self.disk, c.history_disk);
        self.cold_mb.setEnabled(c.history_disk);
        self.cold_total_mb.setEnabled(c.history_disk);
        set_on(&self.notifications, c.notifications);
        set_on(&self.bell_sound, c.bell_sound);
        self.clipboard.selectItemAtIndex(CLIPS.iter().position(|m| *m == c.clipboard_notice).unwrap_or(0) as isize);
        set_on(&self.menu_bar_icon, c.menu_bar_icon);
        set_on(&self.shell_integration, c.shell_integration);
        self.notify_interval.setEnabled(c.notifications);
    }

    /// The settings the controls show, or the keys whose text the file would not accept.
    pub fn read(&self, current: &Config) -> Result<Config, Vec<&'static str>> {
        let mut c = current.clone();
        let at = usize::try_from(self.theme.indexOfSelectedItem()).unwrap_or(0);
        c.theme = match self.themes.get(at) {
            None => ThemeName::System,
            // The theme in force stays as it is, also one whose file is gone.
            Some(e) if e.id == current.theme.id() => current.theme.clone(),
            // A theme whose file went while the window was open keeps its name too (ThemeName::parse_id).
            Some(e) => ThemeName::parse_id(&e.id).unwrap_or(ThemeName::Dark),
        };
        if let Some(f) = usize::try_from(self.font.indexOfSelectedItem()).ok().and_then(|i| self.fonts.get(i)) {
            c.font = f.clone();
        }
        c.cursor_blink = on(&self.blink);
        c.status_line = on(&self.status_line);
        c.option_as_meta = METAS[usize::try_from(self.meta.indexOfSelectedItem()).unwrap_or(0).min(3)];
        c.command = ferma_config::split_command(&text_of(&self.command));
        c.editor = text_of(&self.editor).trim().to_string();
        c.new_tab_dir = self.new_dir(false).unwrap_or(c.new_tab_dir);
        c.new_window_dir = self.new_dir(true).unwrap_or(c.new_window_dir);
        c.history_disk = on(&self.disk);
        c.notifications = on(&self.notifications);
        c.bell_sound = on(&self.bell_sound);
        c.clipboard_notice = CLIPS[usize::try_from(self.clipboard.indexOfSelectedItem()).unwrap_or(0).min(2)];
        c.menu_bar_icon = on(&self.menu_bar_icon);
        c.shell_integration = on(&self.shell_integration);
        // A colour the well shows unchanged stays as it was: the file only gets what was chosen.
        let pick = |w: &NSColorWell, base: ferma_render::Rgba, was: Option<[u8; 3]>| {
            let rgb = rgb_of(w);
            let shown = was.unwrap_or([base.0[0], base.0[1], base.0[2]]);
            if rgb == shown { was } else { Some(rgb) }
        };
        let old = Theme::from_config(&current.resolved(self.system_dark));
        c.colors.foreground = pick(&self.wells.foreground, old.foreground, current.colors.foreground);
        c.colors.background = pick(&self.wells.background, old.background, current.colors.background);
        c.colors.cursor = pick(&self.wells.cursor, old.cursor, current.colors.cursor);
        c.colors.selection = pick(&self.wells.selection, old.selection, current.colors.selection);
        for (i, w) in self.wells.palette.iter().enumerate() {
            c.colors.palette[i] = pick(w, old.palette[i], current.colors.palette[i]);
        }
        let mut bad = Vec::new();
        self.quick.read(&mut c, &mut bad);
        for (field, key) in [
            (&self.font_size, "font_size"),
            (&self.kill_grace, "session.kill_grace"),
            (&self.idle_after, "session.idle_after"),
            (&self.hot_rows, "history.hot_rows"),
            (&self.warm_mb, "history.warm_mb"),
            (&self.warm_total_mb, "history.warm_total_mb"),
            (&self.cold_mb, "history.cold_mb"),
            (&self.cold_total_mb, "history.cold_total_mb"),
            (&self.notify_interval, "notifications.min_interval"),
        ] {
            // "1,5" is a decimal comma; "10,240" is not taken (ferma_config::number_text).
            let text = ferma_config::number_text(&text_of(field)).unwrap_or_default();
            match ferma_config::with_value(&c, key, &text) {
                Some(next) => c = next,
                None => bad.push(key),
            }
        }
        if bad.is_empty() { Ok(c) } else { Err(bad) }
    }

    /// FR-WIN-11: the shortcut field, for a keyboard without the key of the default one.
    pub fn wait_for_keys(&self) {
        self.quick.shortcut.wait();
    }

    /// The field waits no more; `false`: it did not.
    pub fn stop_keys(&self) -> bool {
        let waited = self.quick.shortcut.waits();
        self.quick.shortcut.done();
        waited
    }

    pub fn keys_wait(&self) {
        self.quick.waits_told();
    }

    /// Why the keys just pressed cannot be the shortcut; the field waits for others.
    pub fn keys_refused(&self, why: String) {
        self.quick.tell(Some(why), "");
    }

    /// For the tests: the shortcut field, the line beside it and the line under it.
    pub fn quick_told(&self) -> [String; 3] {
        [text_of(&self.quick.shortcut), text_of(&self.quick.hint), text_of(&self.quick.note)]
    }

    /// The stepper changed: its value goes into the size field.
    pub fn step_font(&self) {
        let v = self.stepper.doubleValue();
        self.font_size.setStringValue(&NSString::from_str(&format!("{v}")));
    }

    /// FERMA_DEBUG_SNAPSHOT: the window as a PNG, for checks without Screen Recording.
    pub fn snapshot(&self, path: &std::path::Path) {
        snapshot_window(&self.window, path);
    }
}

/// Any window of the app as a PNG, title bar included (FERMA_DEBUG_SNAPSHOT checks).
pub fn snapshot_window(window: &NSWindow, path: &std::path::Path) {
    let Some(content) = window.contentView() else { return };
    // The frame view also draws the title bar and the tab buttons.
    // SAFETY: the content view of a live window; its superview is the window frame view.
    let view = unsafe { content.superview() }.unwrap_or(content);
    let bounds = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(bounds) else { return };
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    // SAFETY: an empty property dictionary is valid for PNG.
    let data = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    if let Some(data) = data {
        let _ = std::fs::write(path, data.to_vec());
    }
}
