//! The tab bar in the title bar (ADR-0020): layers of their own over the Metal layer. Their
//! grounds are layer colours (a hover changes a colour, nothing is drawn); their pictures
//! (a tab's mark, title and number, the icons, the chip) are drawn off the main thread in one
//! batch and put in place when they come back. No frame of the terminal draws the bar.

use std::time::Instant;

use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGImage};
use objc2_foundation::{NSArray, NSNumber, NSString};
use objc2_quartz_core::{CABasicAnimation, CAFrameRateRange, CAGradientLayer, CALayer, CAMediaTiming, CATransaction};

use ferma_render::Rgba;
use ferma_render::tabbar::{BarIcon, TAB_CLOSE, TAB_PAD_RIGHT, TabSpec, end_room};

use super::app::SeenStrip;
use crate::tabbar::{BAR, BUTTON, Geometry, KEEP, MENU, Span};

/// Where the words beside the pin start: a pill has room of its own on its left.
const KEEP_WORDS_AT: f64 = KEEP - 8.0;

/// The words beside the pin of the quick terminal.
fn keep_words(c: &Colors, on: Option<bool>) -> Vec<(String, Rgba)> {
    vec![("Keep Open".into(), if on == Some(true) { c.icon } else { c.pin })]
}

/// What the pointer is over in the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Sessions,
    Plus,
    Menu,
    Overflow,
    Chip,
    /// FR-AG-13: the mark of the account's limit.
    Limit,
    /// FR-WIN-11: the pin of the quick terminal, Keep Open.
    Keep,
    /// A tab, by its place in the whole list, and its close button.
    Tab(usize),
    Close(usize),
    /// The empty bar: it drags the window.
    Empty,
}

/// The bar's colours, from the theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub bar: Rgba,
    /// The tab in front: the terminal's ground, so the two are one.
    pub active: Rgba,
    pub hover: Rgba,
    pub separator: Rgba,
    pub rule: Rgba,
    pub accent: Rgba,
    pub flash: Rgba,
    pub icon: Rgba,
    /// FR-TAB-15: the pin of a tab in the back; one in front or under the pointer has `icon`'s.
    pub pin: Rgba,
    pub pin_front: Rgba,
    pub pill: Rgba,
    /// The outline of a tab being dragged.
    pub lift: Rgba,
}

/// A tab as the bar shows it; the spec's size is the bar's to set.
#[derive(Clone, Debug, PartialEq)]
pub struct TabView {
    pub id: u32,
    pub index: usize,
    pub spec: TabSpec,
    pub active: bool,
    pub flash: bool,
    pub hover: bool,
    /// FR-TAB-15: a pin, always shown, in place of the close button.
    pub pinned: bool,
}

/// The progress of a tab's program (FR-TAB-17).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// Of 100; None: under way, no one knows how far.
    pub share: Option<u8>,
    pub color: Rgba,
}

/// The height of the strip, in points.
const STRIP: f64 = 2.0;

/// The layers of a strip: made with the first progress of a tab, gone with the last.
struct StripLayers {
    track: Retained<CALayer>,
    done: Retained<CALayer>,
    /// What they show, at which width of the tab, and since when.
    shown: Option<(Strip, f64, Instant)>,
}

/// How long the strip takes from one share to the next: as long as the step before lasted, so a
/// program that tells it evenly has an even strip. None: it is put there at once (the first
/// share, another colour or width, a new run from a smaller share).
fn step(before: Option<(Strip, f64, Instant)>, want: Strip, width: f64, now: Instant) -> Option<f64> {
    let (was, w, at) = before?;
    let on = was.color == want.color && w == width && was.share? < want.share?;
    on.then(|| now.duration_since(at).as_secs_f64().clamp(0.1, 0.4))
}

/// What the bar shows now.
pub struct State<'a> {
    pub geo: &'a Geometry,
    pub tabs: Vec<TabView>,
    pub colors: Colors,
    pub scale: f64,
    pub width: f64,
    /// The chip's runs of text and their colours.
    pub chip: Option<Vec<(String, Rgba)>>,
    /// FR-AG-13: the mark of the account's limit: its runs and its ground.
    pub limit: Option<(Vec<(String, Rgba)>, Rgba)>,
    /// FR-WIN-11: the pin of the quick terminal, pressed or not; None in other windows.
    pub keep: Option<bool>,
    pub hover: Option<Part>,
    /// A tab being dragged: its session, its left edge in points (it follows the pointer), and
    /// whether the pointer is out of the window (it is carried away: dimmed in the bar).
    pub drag: Option<(u32, f64, bool)>,
    /// Reduce Motion: the tabs jump to their places instead of sliding.
    pub reduce_motion: bool,
}

/// Which icon or pill layer a picture is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Sessions,
    Plus,
    Menu,
    Overflow,
    Chip,
    /// FR-AG-13.
    Limit,
    /// FR-WIN-11: the pin of the quick terminal and the words beside it.
    Keep,
    KeepWords,
    /// The close button of every tab.
    Close,
    /// The pin of every pinned tab: at rest, and in front or under the pointer.
    Pin,
    PinFront,
}

/// The pictures of a tab's button, kept for every tab.
const BUTTONS: [Which; 3] = [Which::Close, Which::Pin, Which::PinFront];

/// A picture to draw off the main thread, for a place in the bar.
#[derive(Clone)]
pub enum Job {
    Tab(usize, u64, TabSpec),
    Icon(Which, u64, BarIcon, Rgba, f64, f64),
    Pill(Which, u64, Vec<(String, Rgba)>, Rgba, f64, f64),
}

/// A picture back from its thread.
pub enum Drawn {
    Tab(usize, u64, Option<CFRetained<CGImage>>),
    Picture(Which, u64, Option<CFRetained<CGImage>>, f64),
}

/// The pictures of the bar travel from their thread to the main one.
struct SendDrawn(Vec<Drawn>);
// SAFETY: they hold CGImages, immutable and safe to use from any thread (Core Graphics
// documents them so); they are only handed over.
unsafe impl Send for SendDrawn {}

/// Batches of pictures of a window's bar, on their way to the bar's thread.
type Batches = std::sync::mpsc::Sender<(usize, Vec<Job>)>;

thread_local! {
    static WORKER: std::cell::RefCell<Option<Batches>> = const { std::cell::RefCell::new(None) };
}

/// Asks for pictures of window `wid`'s bar: one thread draws them for every window, started
/// the first time and waiting for work after (no CPU at rest). Batches that came while it drew
/// are merged, the newest picture of each place kept (a live resize asks for many).
pub fn submit(wid: usize, jobs: Vec<Job>) {
    WORKER.with(|w| {
        let mut w = w.borrow_mut();
        if w.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<(usize, Vec<Job>)>();
            if std::thread::Builder::new().name("ferma-bar".into()).spawn(move || work(rx)).is_ok() {
                *w = Some(tx);
            }
        }
        if let Some(tx) = w.as_ref() {
            let _ = tx.send((wid, jobs));
        }
    });
}

/// Where a job draws, to keep the newest of each.
fn place(j: &Job) -> (u8, usize) {
    match j {
        Job::Tab(slot, ..) => (0, *slot),
        Job::Icon(w, ..) | Job::Pill(w, ..) => (1, *w as usize),
    }
}

fn work(rx: std::sync::mpsc::Receiver<(usize, Vec<Job>)>) {
    while let Ok(first) = rx.recv() {
        let mut batches = vec![first];
        while let Ok(more) = rx.try_recv() {
            batches.push(more);
        }
        // The newest job of each place of each window.
        let mut latest: Vec<(usize, Job)> = Vec::new();
        for (wid, jobs) in batches {
            for j in jobs {
                let key = (wid, place(&j));
                latest.retain(|(w, old)| (*w, place(old)) != key);
                latest.push((wid, j));
            }
        }
        let mut wids: Vec<usize> = latest.iter().map(|(w, _)| *w).collect();
        wids.sort_unstable();
        wids.dedup();
        for wid in wids {
            let jobs: Vec<Job> = latest.iter().filter(|(w, _)| *w == wid).map(|(_, j)| j.clone()).collect();
            let done = SendDrawn(draw(jobs));
            dispatch2::DispatchQueue::main().exec_async(move || {
                let done = done;
                super::app::later_window(wid, move |a| a.bar_drawn(done.0));
            });
        }
    }
}

/// Draws a batch of pictures: called on the bar's thread (Core Graphics and Core Text only).
pub fn draw(jobs: Vec<Job>) -> Vec<Drawn> {
    use ferma_render::tabbar::{icon_picture, pill_picture, tab_picture};
    jobs.into_iter()
        .map(|j| match j {
            Job::Tab(slot, job, spec) => Drawn::Tab(slot, job, tab_picture(&spec)),
            Job::Icon(w, job, icon, color, size, scale) => {
                Drawn::Picture(w, job, icon_picture(icon, color, size, scale), size)
            }
            Job::Pill(w, job, runs, ground, h, scale) => match pill_picture(&runs, ground, h, scale) {
                Some((image, width)) => Drawn::Picture(w, job, Some(image), width),
                None => Drawn::Picture(w, job, None, 0.0),
            },
        })
        .collect()
}

/// The soft edge of a tab's end that gives way to its close button.
const FADE: f64 = 18.0;

struct Slot {
    /// The session whose tab it shows: another one clears its picture until its own comes.
    id: u32,
    ground: Retained<CALayer>,
    label: Retained<CALayer>,
    /// Under the close button of a tab in the back: the tab's ground over its end, as high as the
    /// tab, coming in softly over what is left of it.
    cover: Retained<CAGradientLayer>,
    close: Retained<CALayer>,
    accent: Retained<CALayer>,
    separator: Retained<CALayer>,
    /// Which picture its button has.
    button: Which,
    spec: Option<TabSpec>,
    job: u64,
    strip: Option<StripLayers>,
    /// What its layers were last set from (`digest`), 0 for nothing: a tab whose place, state and
    /// colours stay is not touched (a new line under its title is a new picture only).
    applied: u64,
}

/// A picture of the tabs' buttons, one for every tab.
#[derive(Default)]
struct Button {
    key: String,
    job: u64,
    image: Option<CFRetained<CGImage>>,
}

/// An icon or a pill whose picture is drawn off the main thread.
struct Picture {
    which: Which,
    ground: Retained<CALayer>,
    layer: Retained<CALayer>,
    key: String,
    job: u64,
    /// Its width in points once drawn (the chip's text decides it), and the width the bar was
    /// last laid out with.
    width: f64,
    laid: f64,
    /// The width the key asks for was drawn.
    drawn: bool,
    /// What its layers were last set from, 0 for nothing (as `Slot::applied`).
    applied: u64,
}

pub struct Bar {
    root: Retained<CALayer>,
    rule: Retained<CALayer>,
    /// FR-TAB-15: the gap after the pinned tabs, the bar's ground, and the line that ends it.
    gap: Retained<CALayer>,
    gap_line: Retained<CALayer>,
    slots: Vec<Slot>,
    pictures: Vec<Picture>,
    /// In the order of `BUTTONS`.
    buttons: [Button; 3],
    /// The pinned tabs and the width of the bar as last laid out: a pin or an unpin slides
    /// every tab to its place, a resize sets them at once.
    pinned: Vec<u32>,
    width: f64,
    scale: f64,
    jobs: u64,
    flipped: bool,
    /// What the bar's own layers were last set from (as `Slot::applied`).
    applied: u64,
    /// For the tests: how many times layers of a tab, a button or the bar itself were set.
    layer_sets: u64,
}

/// A digest of what a group of layers is set from: the same digest, nothing to set.
fn digest(of: impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    // Not 0: that is "never set".
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(of) | 1
}

fn button_at(w: Which) -> usize {
    BUTTONS.iter().position(|b| *b == w).unwrap_or(0)
}

fn color(c: Rgba) -> CFRetained<CGColor> {
    let f = |v: u8| f64::from(v) / 255.0;
    CGColor::new_srgb(f(c.0[0]), f(c.0[1]), f(c.0[2]), f(c.0[3]))
}

fn sublayer(parent: &CALayer) -> Retained<CALayer> {
    let l = CALayer::new();
    parent.addSublayer(&l);
    l
}

fn set_image(l: &CALayer, image: Option<&CGImage>, scale: f64) {
    // SAFETY: a CGImage is a Core Foundation object, toll-free an Objective-C object, which is
    // what CALayer.contents takes.
    let contents = image.map(|i| unsafe { &*(i as *const CGImage).cast::<objc2::runtime::AnyObject>() });
    // SAFETY: contents accepts a CGImage or nothing.
    unsafe { l.setContents(contents) };
    l.setContentsScale(scale);
}

/// Clear at its left edge, `ground` from the second stop on.
fn set_cover(l: &CAGradientLayer, ground: Rgba) {
    let [r, g, b, _] = ground.0;
    let (clear, full) = (color(Rgba([r, g, b, 0])), color(ground));
    // A CGColor is a Core Foundation object, toll-free an Objective-C object.
    let object = |c: &CGColor| -> *const objc2::runtime::AnyObject { (c as *const CGColor).cast() };
    // SAFETY: both colours live to the end of this function, and the array keeps its own hold.
    let colors = unsafe { [&*object(&clear), &*object(&full), &*object(&full)] };
    // SAFETY: an array of CGColors is what CAGradientLayer.colors takes.
    unsafe { l.setColors(Some(&NSArray::from_slice(&colors))) };
}

/// Layer changes without Core Animation's implicit animations.
fn still(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

/// Tabs sliding to their places (a close, a reorder): eased, as AppKit's tab bars do.
fn glide(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setAnimationDuration(0.18);
    f();
    CATransaction::commit();
}

/// A change of colour that eases in, as AppKit's hovers do.
fn soft(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setAnimationDuration(0.12);
    f();
    CATransaction::commit();
}

/// The width of layer `l` from `from` to what it is now, at one speed, led by the render
/// server. Sixty steps a second on any display: a strip moves by less than a pixel in each, and
/// 120 would only cost twice as much.
fn widen(l: &CALayer, from: f64, secs: f64) {
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("bounds.size.width")));
    // SAFETY: an NSNumber is the value a scalar key path animates.
    unsafe { a.setFromValue(Some(NSNumber::new_f64(from).as_ref())) };
    a.setDuration(secs);
    a.setPreferredFrameRateRange(CAFrameRateRange { minimum: 30.0, maximum: 60.0, preferred: 60.0 });
    l.addAnimation_forKey(&a, Some(&NSString::from_str("step")));
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

/// A frame in pixels from the view's top left (x, y, width, height), for the tests.
pub type Pixels = (f32, f32, f32, f32);

impl Bar {
    /// The bar's layers, over `parent` (the view's Metal layer).
    pub fn new(parent: &CALayer) -> Bar {
        let root = CALayer::new();
        root.setZPosition(2.0);
        root.setMasksToBounds(true);
        still(|| root.setHidden(true));
        parent.addSublayer(&root);
        let rule = sublayer(&root);
        let gap = sublayer(&root);
        let gap_line = sublayer(&gap);
        still(|| gap.setHidden(true));
        let shown = [Which::Sessions, Which::Plus, Which::Menu, Which::Overflow, Which::Chip, Which::Limit];
        let pictures = shown
            .into_iter()
            .chain([Which::Keep, Which::KeepWords])
            .map(|which| {
                let ground = sublayer(&root);
                ground.setCornerRadius(if matches!(which, Which::Chip | Which::Overflow | Which::Limit) {
                    12.0
                } else {
                    7.0
                });
                let layer = sublayer(&ground);
                // SAFETY: a constant of Core Animation.
                layer.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityCenter });
                still(|| ground.setHidden(true));
                Picture {
                    which,
                    ground,
                    layer,
                    key: String::new(),
                    job: 0,
                    width: 0.0,
                    laid: 0.0,
                    drawn: false,
                    applied: 0,
                }
            })
            .collect();
        Bar {
            root,
            rule,
            gap,
            gap_line,
            slots: Vec::new(),
            pictures,
            buttons: Default::default(),
            pinned: Vec::new(),
            width: 0.0,
            scale: 1.0,
            jobs: 0,
            flipped: parent.isGeometryFlipped(),
            applied: 0,
            layer_sets: 0,
        }
    }

    fn picture(&self, w: Which) -> Option<&Picture> {
        self.pictures.iter().find(|p| p.which == w)
    }

    /// The chip's width in points: as drawn when its text is the same, else a guess until
    /// its picture comes (the bar is laid out again then).
    pub fn chip_width(&self, runs: &[(String, Rgba)]) -> f64 {
        self.pill_width(Which::Chip, runs)
    }

    /// The width of the pin of the quick terminal with its words (FR-WIN-11).
    pub fn keep_width(&self, c: &Colors, on: bool) -> f64 {
        KEEP_WORDS_AT + self.pill_width(Which::KeepWords, &keep_words(c, Some(on)))
    }

    /// A pill's width in points (the chip's, FR-AG-13 the limit's), as `chip_width`.
    pub fn pill_width(&self, which: Which, runs: &[(String, Rgba)]) -> f64 {
        let key = format!("{runs:?}");
        match self.picture(which) {
            Some(p) if p.drawn && p.key.starts_with(&key) => p.width,
            _ => {
                let chars: usize = runs.iter().map(|r| r.0.chars().count()).sum();
                (chars as f64 * 7.0 + 18.0 + 5.0 * runs.len().saturating_sub(1) as f64).ceil()
            }
        }
    }

    /// Puts the bar in its state; pictures that must change go to `spawn` (drawn off the main
    /// thread, put in place by `drawn`). Nothing changes when nothing did.
    pub fn sync(&mut self, s: &State<'_>, spawn: &mut dyn FnMut(Vec<Job>)) {
        let mut jobs = Vec::new();
        // One transaction for the bar: what changed goes to the render server in one message.
        // A transaction a group of layers sent some forty for a new line under one title, about
        // 1 ms of the window each time (FR-AG-12, scripts/bench-agents).
        CATransaction::begin();
        self.lay_out(s, &mut jobs);
        CATransaction::commit();
        if !jobs.is_empty() {
            spawn(jobs);
        }
    }

    /// `sync` inside its transaction.
    fn lay_out(&mut self, s: &State<'_>, jobs: &mut Vec<Job>) {
        let c = s.colors;
        self.scale = s.scale;
        let parent = self.root.superlayer();
        let flipped = parent.as_ref().is_some_and(|p| p.isGeometryFlipped());
        self.flipped = flipped;
        let parent_h = parent.as_ref().map_or(BAR, |p| p.bounds().size.height);
        // A y from the top of the bar, as its layers place it.
        let y = |top: f64, h: f64| if flipped { top } else { BAR - top - h };
        let hair = 1.0 / s.scale.max(1.0);
        // As the tabs do, over the line under the bar: no scrap of it shows between them.
        let border = s.geo.border();
        let own = digest((
            (s.width.to_bits(), parent_h.to_bits(), hair.to_bits(), flipped),
            (c.bar.0, c.rule.0, c.separator.0),
            border.map(|(x0, x1)| (x0.to_bits(), x1.to_bits())),
        ));
        if self.applied != own {
            self.applied = own;
            self.layer_sets += 1;
            still(|| {
                self.root.setHidden(false);
                self.root.setFrame(rect(0.0, if flipped { 0.0 } else { parent_h - BAR }, s.width, BAR));
                self.root.setBackgroundColor(Some(&color(c.bar)));
                self.rule.setFrame(rect(0.0, y(BAR - hair, hair), s.width, hair));
                self.rule.setBackgroundColor(Some(&color(c.rule)));
                self.gap.setHidden(border.is_none());
                if let Some((x0, x1)) = border {
                    self.gap.setFrame(rect(x0, 0.0, x1 - x0, BAR));
                    self.gap.setBackgroundColor(Some(&color(c.bar)));
                    self.gap_line.setFrame(rect(x1 - x0 - hair, 0.0, hair, BAR));
                    self.gap_line.setBackgroundColor(Some(&color(c.separator)));
                }
            });
        }
        // The pictures of the tabs' buttons, one of each for every tab; a pin's only once there
        // is a pinned tab.
        let pins: Vec<u32> = s.tabs.iter().filter(|t| t.pinned).map(|t| t.id).collect();
        for (which, icon, color) in [
            (Which::Close, BarIcon::Close, c.icon),
            (Which::Pin, BarIcon::Pin, c.pin),
            (Which::PinFront, BarIcon::Pin, c.pin_front),
        ] {
            let key = format!("{color:?}{}", s.scale);
            let b = &mut self.buttons[button_at(which)];
            if b.key != key && (which == Which::Close || !pins.is_empty()) {
                self.jobs += 1;
                (b.key, b.job) = (key, self.jobs);
                jobs.push(Job::Icon(which, self.jobs, icon, color, TAB_CLOSE, s.scale));
            }
        }
        let repinned = self.pinned != pins && self.width == s.width;
        (self.pinned, self.width) = (pins, s.width);
        // A slot (its layers) per tab, kept by the tab's session: a tab that moves (a reorder, a
        // tab closed before it) slides there with its picture; a new tab takes a free slot.
        let mut owner: Vec<Option<usize>> = vec![None; self.slots.len()];
        let mut placed: Vec<bool> = vec![false; s.tabs.len()];
        for (vi, t) in s.tabs.iter().enumerate() {
            if let Some(si) = self.slots.iter().position(|sl| sl.id != 0 && sl.id == t.id)
                && owner[si].is_none()
            {
                owner[si] = Some(vi);
                placed[vi] = true;
            }
        }
        for (vi, done) in placed.iter_mut().enumerate() {
            if *done {
                continue;
            }
            let si = match owner.iter().position(Option::is_none) {
                Some(si) => si,
                None => {
                    let ground = sublayer(&self.root);
                    let label = sublayer(&ground);
                    // SAFETY: a constant of Core Animation.
                    label.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityCenter });
                    // A picture of another width, until its own comes, stays inside the tab.
                    label.setMasksToBounds(true);
                    let cover = CAGradientLayer::new();
                    cover.setStartPoint(CGPoint::new(0.0, 0.5));
                    cover.setEndPoint(CGPoint::new(1.0, 0.5));
                    ground.addSublayer(&cover);
                    let close = sublayer(&ground);
                    close.setCornerRadius(4.0);
                    set_image(&close, self.buttons[0].image.as_deref(), s.scale);
                    let accent = sublayer(&ground);
                    let separator = sublayer(&ground);
                    still(|| ground.setHidden(true));
                    let button = Which::Close;
                    self.slots.push(Slot {
                        id: 0,
                        ground,
                        label,
                        cover,
                        close,
                        accent,
                        separator,
                        button,
                        spec: None,
                        job: 0,
                        strip: None,
                        applied: 0,
                    });
                    owner.push(None);
                    self.slots.len() - 1
                }
            };
            owner[si] = Some(vi);
            *done = true;
        }
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let place = owner[i].and_then(|vi| {
                let t = &s.tabs[vi];
                s.geo.tabs.iter().find(|g| g.0 == t.index).map(|g| (t, g.1))
            });
            let Some((t, (x0, x1))) = place else {
                if !slot.ground.isHidden() {
                    // Hidden, and its picture let go: a wide window that closed many tabs keeps
                    // no memory for them.
                    still(|| {
                        slot.ground.setHidden(true);
                        set_image(&slot.label, None, s.scale);
                    });
                }
                slot.spec = None;
                slot.id = 0;
                slot.applied = 0;
                // A picture still on its way is for no one now.
                slot.job = 0;
                continue;
            };
            let w = x1 - x0;
            let ground = match () {
                _ if t.flash => c.flash,
                _ if t.active => c.active,
                _ if t.hover => c.hover,
                _ => c.bar,
            };
            let close_hover = s.hover == Some(Part::Close(t.index));
            // The close button lights round as on the tab in front; on a tab in the back it takes the
            // place of its number or share, a cover of the tab's ground under it.
            let close_ground = close_hover.then_some(c.separator);
            let dragged = s.drag.filter(|d| d.0 == t.id);
            let show_close = (t.active || t.hover || t.pinned) && t.spec.edit.is_none() && dragged.is_none();
            // A pinned tab has nothing under its pin.
            let covered = (show_close && !t.active && !t.pinned)
                .then(|| end_room(&TabSpec { width: w, title: String::new(), doing: String::new(), ..t.spec.clone() }));
            let other = slot.id != t.id;
            let button = match () {
                _ if !t.pinned => Which::Close,
                _ if t.active || close_hover => Which::PinFront,
                _ => Which::Pin,
            };
            if slot.button != button {
                slot.button = button;
                let image = self.buttons[button_at(button)].image.as_deref();
                // The cross fades into the pin; on a tab just come there is nothing to fade from.
                let put = || set_image(&slot.close, image, s.scale);
                if other || s.reduce_motion { still(put) } else { soft(put) }
            }
            // Everything the layers below are set from goes into it: what is left out is not set again
            // when it changes.
            let applied = digest((
                (t.id, dragged.map_or(x0, |d| d.1).to_bits(), w.to_bits(), hair.to_bits(), flipped),
                (show_close, covered.map(f64::to_bits), t.active, t.pinned, t.hover, close_hover, dragged.map(|d| d.2)),
                (ground.0, close_ground.map(|g| g.0), c.active.0, c.accent.0, c.separator.0, c.lift.0),
            ));
            if other || slot.applied != applied {
                slot.applied = applied;
                self.layer_sets += 1;
                // It slides only to another place at the same width: a resize sets tabs at once (their
                // titles are drawn for the new width at once too).
                let same_width = (slot.ground.bounds().size.width - (x1 - x0)).abs() < 0.5;
                let was_there = !slot.ground.isHidden() && !other && (same_width || repinned);
                slot.id = t.id;
                // A dragged tab follows the pointer; the others slide to their places.
                let frame = rect(dragged.map_or(x0, |d| d.1), 0.0, w, BAR);
                if was_there && dragged.is_none() && !s.reduce_motion {
                    still(|| slot.ground.setHidden(false));
                    glide(|| slot.ground.setFrame(frame));
                } else {
                    still(|| {
                        slot.ground.setHidden(false);
                        slot.ground.setFrame(frame);
                    });
                }
                if dragged.is_some() && slot.ground.zPosition() == 0.0 {
                    // Lifted: last among its siblings, drawn over the others whatever reads zPosition.
                    let root = self.root.clone();
                    still(|| root.addSublayer(&slot.ground));
                }
                still(|| {
                    slot.label.setFrame(rect(0.0, 0.0, w, BAR));
                    let cx = w - TAB_PAD_RIGHT - TAB_CLOSE;
                    slot.close.setFrame(rect(cx, y((BAR - TAB_CLOSE) / 2.0, TAB_CLOSE), TAB_CLOSE, TAB_CLOSE));
                    slot.close.setHidden(!show_close);
                    slot.cover.setHidden(covered.is_none());
                    if let Some(room) = covered {
                        let wide = room + FADE;
                        slot.cover.setFrame(rect(w - wide, 0.0, wide, BAR));
                        let stops = [0.0, FADE / wide, 1.0].map(NSNumber::new_f64);
                        slot.cover.setLocations(Some(&NSArray::from_retained_slice(&stops)));
                    }
                    slot.accent.setFrame(rect(0.0, y(0.0, 2.0), w, 2.0));
                    slot.accent.setBackgroundColor(Some(&color(c.accent)));
                    // The line of the tab in front goes while it is lifted (its corners are round).
                    slot.accent.setHidden(!t.active || dragged.is_some());
                    slot.separator.setFrame(rect(w - hair, 0.0, hair, BAR));
                    slot.separator.setBackgroundColor(Some(&color(c.separator)));
                    slot.separator.setHidden(dragged.is_some());
                    if let Some(s) = &slot.strip {
                        s.track.setHidden(dragged.is_some());
                    }
                    // Lifted while dragged: above the others, a shadow, round corners; carried out of
                    // the window: pale, its copy goes with the pointer.
                    slot.ground.setZPosition(if dragged.is_some() { 5.0 } else { 0.0 });
                    slot.ground.setCornerRadius(if dragged.is_some() { 7.0 } else { 0.0 });
                    // A quiet outline in the theme's colour of progress: the lifted tab reads in any
                    // theme, its round corners too.
                    slot.ground.setBorderWidth(if dragged.is_some() { 1.0 } else { 0.0 });
                    slot.ground.setBorderColor(Some(&color(c.lift)));
                    slot.ground.setShadowOpacity(if dragged.is_some_and(|d| !d.2) { 0.35 } else { 0.0 });
                    slot.ground.setShadowRadius(8.0);
                    slot.ground.setShadowOffset(CGSize::new(0.0, if flipped { 3.0 } else { -3.0 }));
                    slot.ground.setOpacity(if dragged.is_some_and(|d| d.2) { 0.35 } else { 1.0 });
                });
                soft(|| {
                    slot.ground.setBackgroundColor(Some(&color(if dragged.is_some() { c.active } else { ground })));
                    slot.close.setBackgroundColor(close_ground.map(color).as_deref());
                    set_cover(&slot.cover, ground);
                });
            }
            if other {
                // Nor its strip: from another tab's width it would glide to this one's.
                if let Some(s) = slot.strip.as_mut() {
                    s.shown = None;
                }
                // Not another tab's title while this one's is drawn, and its own asked for even
                // when it would look the same (two tabs of one folder).
                still(|| set_image(&slot.label, None, s.scale));
                slot.spec = None;
            }
            let spec = TabSpec { width: w, height: BAR, scale: s.scale, ..t.spec.clone() };
            if slot.spec.as_ref() != Some(&spec) {
                self.jobs += 1;
                slot.job = self.jobs;
                slot.spec = Some(spec.clone());
                jobs.push(Job::Tab(i, self.jobs, spec));
            }
        }
        // The buttons, the button of the tabs that do not fit, and the chip.
        let overflow_runs = vec![(format!("+{}", s.geo.overflow.map_or(0, |o| o.1)), c.icon)];
        let keep = s.geo.keep.filter(|_| s.keep.is_some());
        let parts: [(Which, Option<Span>, Part); 8] = [
            (Which::Sessions, s.geo.sessions, Part::Sessions),
            (Which::Plus, Some(s.geo.plus), Part::Plus),
            (Which::Menu, Some(s.geo.menu), Part::Menu),
            (Which::Overflow, s.geo.overflow.map(|o| o.0), Part::Overflow),
            (Which::Chip, s.geo.chip, Part::Chip),
            (Which::Limit, s.geo.limit.filter(|_| s.limit.is_some()), Part::Limit),
            (Which::Keep, keep.map(|k| k.0), Part::Keep),
            (Which::KeepWords, keep.filter(|k| k.1).map(|k| (k.0.0 + KEEP_WORDS_AT, k.0.1)), Part::Keep),
        ];
        for (which, span, part) in parts {
            let Some(p) = self.pictures.iter_mut().find(|p| p.which == which) else { continue };
            let Some((x0, x1)) = span else {
                if !p.ground.isHidden() {
                    still(|| p.ground.setHidden(true));
                }
                p.applied = 0;
                continue;
            };
            let (h, key, job) = match which {
                Which::Chip | Which::Overflow | Which::Limit | Which::KeepWords => {
                    let (runs, ground) = match which {
                        Which::Chip => (s.chip.clone().unwrap_or_default(), c.pill),
                        Which::Limit => s.limit.clone().unwrap_or_default(),
                        Which::KeepWords => (keep_words(&c, s.keep), Rgba([0, 0, 0, 0])),
                        _ => (overflow_runs.clone(), Rgba([0, 0, 0, 0])),
                    };
                    let key = format!("{runs:?}{ground:?}{}", s.scale);
                    (24.0, key, Job::Pill(which, 0, runs, ground, 24.0, s.scale))
                }
                _ => {
                    let (icon, size, ink) = match which {
                        Which::Sessions => (BarIcon::Sessions, BUTTON, c.icon),
                        Which::Plus => (BarIcon::Plus, BUTTON, c.icon),
                        Which::Keep => (BarIcon::Pin, KEEP, if s.keep == Some(true) { c.accent } else { c.pin }),
                        _ => (BarIcon::Chevron, MENU, c.icon),
                    };
                    let key = format!("{icon:?}{ink:?}{}", s.scale);
                    (
                        if which == Which::Menu { BUTTON } else { size },
                        key,
                        Job::Icon(which, 0, icon, ink, size, s.scale),
                    )
                }
            };
            let w = x1 - x0;
            p.laid = w;
            let hovered = s.hover == Some(part) && !matches!(which, Which::Chip | Which::Limit | Which::KeepWords);
            let applied = digest(((x0.to_bits(), w.to_bits(), h.to_bits(), flipped), hovered, c.hover.0));
            if p.applied != applied {
                p.applied = applied;
                self.layer_sets += 1;
                still(|| {
                    p.ground.setHidden(false);
                    p.ground.setFrame(rect(x0, y((BAR - h) / 2.0, h), w, h));
                    // The pin stands at the left of what is lit under it and its words.
                    p.layer.setFrame(rect(0.0, 0.0, if which == Which::Keep { KEEP } else { w }, h));
                });
                soft(|| p.ground.setBackgroundColor(hovered.then(|| color(c.hover)).as_deref()));
            }
            if p.key != key {
                self.jobs += 1;
                p.key = key;
                p.job = self.jobs;
                p.drawn = false;
                jobs.push(match job {
                    Job::Pill(w, _, r, g, h, sc) => Job::Pill(w, self.jobs, r, g, h, sc),
                    Job::Icon(w, _, i, col, size, sc) => Job::Icon(w, self.jobs, i, col, size, sc),
                    j => j,
                });
            }
        }
    }

    pub fn has_strips(&self) -> bool {
        self.slots.iter().any(|s| s.strip.is_some())
    }

    /// FR-TAB-17: puts the strip of every tab shown in its state, `of` its session; only the
    /// layers of one that changed are touched. The render server leads it from a share to the
    /// next (`step`), and Ferma sleeps meanwhile; between steps nothing moves. A busy one stands
    /// still and pale: a piece that runs would keep the render server at work for as long as
    /// the program is busy, hours with an agent. `reduce_motion`: every step at once.
    pub fn set_strips(&mut self, reduce_motion: bool, of: impl Fn(u32) -> Option<Strip>) {
        let top = if self.flipped { BAR - STRIP } else { 0.0 };
        for slot in &mut self.slots {
            let there = slot.id != 0 && !slot.ground.isHidden();
            let Some(want) = there.then(|| of(slot.id)).flatten() else {
                if let Some(s) = slot.strip.take() {
                    still(|| s.track.removeFromSuperlayer());
                }
                continue;
            };
            let w = slot.ground.bounds().size.width;
            let ground = &slot.ground;
            let s = slot.strip.get_or_insert_with(|| {
                let track = sublayer(ground);
                // Lifted (`sync`): its strip shows when it is let go.
                still(|| track.setHidden(ground.zPosition() > 0.0));
                let done = sublayer(&track);
                // It grows from the left.
                still(|| done.setAnchorPoint(CGPoint::new(0.0, 0.0)));
                StripLayers { done, track, shown: None }
            });
            if s.shown.is_some_and(|shown| (shown.0, shown.1) == (want, w)) {
                continue;
            }
            let now = Instant::now();
            let secs = step(s.shown, want, w, now).filter(|_| !reduce_motion);
            s.shown = Some((want, w, now));
            let Rgba([r, g, b, _]) = want.color;
            let (done, alpha) = match want.share {
                Some(p) => (w * f64::from(p) / 100.0, 255),
                None => (w, 110),
            };
            still(|| {
                s.track.setFrame(rect(0.0, top, w, STRIP));
                s.track.setBackgroundColor(Some(&color(Rgba([r, g, b, 56]))));
                s.done.setBackgroundColor(Some(&color(Rgba([r, g, b, alpha]))));
            });
            // From where it is on the screen now, also in the middle of a step.
            // SAFETY: only the width of the copy Core Animation gives is read, at once.
            let from = unsafe { s.done.presentationLayer() }.map_or(0.0, |l| l.bounds().size.width);
            // One transaction: no frame of the end width shows before its glide.
            still(|| {
                s.done.removeAllAnimations();
                s.done.setFrame(rect(0.0, 0.0, done, STRIP));
                if let Some(secs) = secs {
                    widen(&s.done, from, secs);
                }
            });
        }
    }

    /// Pictures came back: each goes in place if it is still the one wanted. True when the
    /// chip's width changed (the bar is laid out again).
    pub fn drawn(&mut self, done: Vec<Drawn>) -> bool {
        let mut relayout = false;
        let scale = self.scale;
        for d in done {
            match d {
                Drawn::Tab(i, job, image) => {
                    if let Some(slot) = self.slots.get(i).filter(|s| s.job == job) {
                        still(|| set_image(&slot.label, image.as_deref(), scale));
                    }
                }
                Drawn::Picture(which, job, image, _) if BUTTONS.contains(&which) => {
                    let b = &mut self.buttons[button_at(which)];
                    if job == b.job {
                        for slot in self.slots.iter().filter(|s| s.button == which) {
                            still(|| set_image(&slot.close, image.as_deref(), scale));
                        }
                        b.image = image;
                    }
                }
                Drawn::Picture(which, job, image, width) => {
                    if let Some(p) = self.pictures.iter_mut().find(|p| p.which == which && p.job == job) {
                        still(|| set_image(&p.layer, image.as_deref(), scale));
                        // Laid out by a guess or an older picture: again, by this one.
                        if matches!(which, Which::Chip | Which::Limit) && (p.laid - width).abs() > 0.5 {
                            relayout = true;
                        }
                        p.width = width;
                        p.drawn = true;
                    }
                }
            }
        }
        relayout
    }

    /// For the tests: a layer's frame in pixels from the top left of the view.
    fn pixels(&self, l: &CALayer, scale: f64) -> Option<Pixels> {
        if l.isHidden() {
            return None;
        }
        let parent = self.root.superlayer()?;
        let r = l.convertRect_toLayer(l.bounds(), Some(&parent));
        let h = parent.bounds().size.height;
        let y = if parent.isGeometryFlipped() { r.origin.y } else { h - r.origin.y - r.size.height };
        Some((
            (r.origin.x * scale) as f32,
            (y * scale) as f32,
            (r.size.width * scale) as f32,
            (r.size.height * scale) as f32,
        ))
    }

    /// For the tests: the picture of `which` is there and shown.
    pub fn shows(&self, which: Which) -> bool {
        // SAFETY: only whether there are contents is read.
        self.picture(which).is_some_and(|p| !p.ground.isHidden() && unsafe { p.layer.contents() }.is_some())
    }

    /// For the tests: where the chip's layer is, and which picture it holds (its address).
    pub fn chip_frame(&self, scale: f64) -> (Option<Pixels>, usize) {
        let Some(p) = self.picture(Which::Chip) else { return (None, 0) };
        let frame = if p.ground.isHidden() { None } else { self.pixels(&p.layer, scale) };
        // SAFETY: only the address of the contents object is read, to compare it.
        let picture = unsafe { p.layer.contents() }.map_or(0, |c| (&*c as *const objc2::runtime::AnyObject) as usize);
        (frame, picture)
    }

    /// The picture of tab `id` (its mark and title) and its width in points: the copy that goes
    /// with the pointer when the tab is carried out of the window.
    pub fn drag_picture(&self, id: u32) -> Option<(Retained<objc2::runtime::AnyObject>, f64)> {
        let slot = self.slots.iter().find(|s| s.id == id && !s.ground.isHidden())?;
        // SAFETY: reads the contents object the layer holds (a CGImage set by `set_image`).
        let contents = unsafe { slot.label.contents() }?;
        Some((contents, slot.ground.bounds().size.width))
    }

    /// For the tests: the frame of tab `id` in pixels from the view's top left, and whether
    /// it is lifted (dragged).
    pub fn tab_frame(&self, id: u32, scale: f64) -> Option<(Pixels, bool)> {
        let slot = self.slots.iter().find(|s| s.id == id && !s.ground.isHidden())?;
        // Lifted: above the others and outlined.
        let lifted = slot.ground.zPosition() > 0.0 && slot.ground.borderWidth() > 0.0;
        // The model frame (where it goes), not a frame halfway through a slide.
        Some((self.pixels(&slot.ground, scale)?, lifted))
    }

    /// For the tests: whether tab `id` shows a pin (true) or a close button (false) now, with
    /// its picture in place; None when neither.
    pub fn tab_pin(&self, id: u32) -> Option<bool> {
        let slot = self.slots.iter().find(|s| s.id == id && !s.ground.isHidden() && !s.close.isHidden())?;
        // SAFETY: only whether there are contents is read.
        unsafe { slot.close.contents() }?;
        Some(slot.button != Which::Close)
    }

    /// For the tests: the strips of progress shown, left to right.
    pub fn strips(&self, scale: f64) -> Vec<SeenStrip> {
        let mut out: Vec<SeenStrip> = self
            .slots
            .iter()
            .filter_map(|slot| {
                let s = slot.strip.as_ref()?;
                Some(SeenStrip {
                    tab: slot.id,
                    frame: self.pixels(&s.track, scale)?,
                    done: (s.done.bounds().size.width * scale) as f32,
                    color: s.shown?.0.color.0,
                })
            })
            .collect();
        out.sort_by(|a, b| a.frame.0.total_cmp(&b.frame.0));
        out
    }

    /// For the tests: how many pictures the bar has asked for so far.
    pub fn jobs(&self) -> u64 {
        self.jobs
    }

    /// For the tests: how many times layers of a tab, a button or the bar itself were set.
    pub fn layer_sets(&self) -> u64 {
        self.layer_sets
    }

    /// For the tests: the bar's frame, and how many tabs have their picture in place.
    pub fn frame(&self, scale: f64) -> (Option<Pixels>, usize) {
        // SAFETY: only whether there are contents is read.
        let drawn =
            self.slots.iter().filter(|s| !s.ground.isHidden() && unsafe { s.label.contents() }.is_some()).count();
        (self.pixels(&self.root, scale), drawn)
    }

    /// For the tests: the end of each shown tab, left to right, given over to its close button, in
    /// points: how wide without its soft edge, and how high; None where nothing gives way.
    pub fn tab_covers(&self) -> Vec<Option<(f64, f64)>> {
        let mut shown: Vec<&Slot> = self.slots.iter().filter(|s| !s.ground.isHidden()).collect();
        shown.sort_by(|a, b| a.ground.frame().origin.x.total_cmp(&b.ground.frame().origin.x));
        let of = |s: &Slot| {
            let size = s.cover.frame().size;
            (!s.cover.isHidden()).then_some((size.width - FADE, size.height))
        };
        shown.into_iter().map(of).collect()
    }

    /// For the tests: the ground colour of each shown tab, left to right, whether its close
    /// button shows, and the button's width in points (its light is that wide).
    pub fn tab_grounds(&self) -> Vec<([u8; 4], bool, f64)> {
        let mut shown: Vec<&Slot> = self.slots.iter().filter(|s| !s.ground.isHidden()).collect();
        shown.sort_by(|a, b| a.ground.frame().origin.x.total_cmp(&b.ground.frame().origin.x));
        shown
            .into_iter()
            .map(|s| {
                let c = s.ground.backgroundColor();
                let comps = c.as_deref().map_or([0.0; 4], |c| {
                    let n = CGColor::number_of_components(Some(c));
                    let p = CGColor::components(Some(c));
                    let mut out = [0.0, 0.0, 0.0, 1.0];
                    if !p.is_null() {
                        for (k, o) in out.iter_mut().enumerate().take(n.min(4)) {
                            // SAFETY: `n` components are there.
                            *o = unsafe { *p.add(k) };
                        }
                    }
                    out
                });
                (comps.map(|v| (v * 255.0).round() as u8), !s.close.isHidden(), s.close.frame().size.width)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_strip_goes_on_as_fast_as_its_program_tells_it() {
        // FR-TAB-17, the owner: the strip went in jerks, ten jumps a second.
        let strip = |share: u8| Strip { share: Some(share), color: Rgba::rgb(1, 2, 3) };
        let t0 = Instant::now();
        let after = |ms| t0 + Duration::from_millis(ms);
        let secs = |before, want, ms| step(Some((before, 240.0, t0)), want, 240.0, after(ms));
        assert_eq!(step(None, strip(5), 240.0, t0), None, "the first one is there at once");
        assert_eq!(secs(strip(5), strip(6), 200), Some(0.2), "the next takes what the last one took");
        assert_eq!(secs(strip(5), strip(6), 3), Some(0.1));
        assert_eq!(secs(strip(5), strip(60), 60_000), Some(0.4), "after a long pause it does not crawl");
        assert_eq!(secs(strip(90), strip(2), 200), None, "a new run does not go back");
        let failed = Strip { color: Rgba::rgb(200, 0, 0), ..strip(6) };
        assert_eq!(secs(strip(5), failed, 200), None);
        let busy = Strip { share: None, ..strip(0) };
        assert_eq!((secs(busy, strip(5), 200), secs(strip(5), busy, 200)), (None, None));
        assert_eq!(step(Some((strip(5), 240.0, t0)), strip(6), 120.0, after(200)), None, "a resize is not a step");
    }
}
