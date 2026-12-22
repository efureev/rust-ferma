//! In-window notices (ADR-0019): the messages of a window as cards on Core Animation layers
//! over the terminal, above the session line. A card's picture is drawn off the main thread
//! (`ferma_render::notice`); its motion is Core Animation's, run by the render server; the
//! frames of the terminal never draw it, and nothing runs while no card moves.

use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGImage, CGPath};
use objc2_foundation::{NSNumber, NSString};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CATransaction, CATransform3D,
};

use crate::draw::{Banner, BannerAction, Kind, Topic};
use ferma_render::Rgba;
use ferma_render::notice::{NoticeIcon, NoticePicture, NoticeSpec, notice_picture, spinner_picture};

/// Points between a card and the right edge, and between it and the session line.
const MARGIN: f64 = 16.0;
const WIDTH: f64 = 380.0;
/// A card that stops all (fermad gone) is wider, in the middle.
const WIDE: f64 = 520.0;
/// How far a card behind the one in front peeks out under it, a step.
const PEEK: f64 = 7.0;

/// Where the cards go, and how they look, as the window has it now.
#[derive(Clone)]
pub struct Place {
    pub parent: Retained<CALayer>,
    pub scale: f64,
    /// The parent layer in points; whether its y goes down.
    pub width: f64,
    pub height: f64,
    pub flipped: bool,
    /// The bottom edge of the cards, in points from the top.
    pub bottom: f64,
    /// The grid, dimmed under a card that stops all, in points from the top.
    pub grid: CGRect,
    pub dark: bool,
    pub reduce_motion: bool,
    /// The colour of each kind (`Kind as usize`), from the theme, and of a card, its title and
    /// its text.
    pub colors: [Rgba; 7],
    pub card: Rgba,
    pub title: Rgba,
    pub text: Rgba,
}

/// What a press on the cards hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Button(usize),
    Close,
    /// The card itself (or one peeking out behind it): nothing to do, but not the terminal's.
    Card,
}

struct Geo {
    w: f64,
    h: f64,
    buttons: Vec<CGRect>,
    close: Option<CGRect>,
}

struct Card {
    banner: Banner,
    layer: Retained<CALayer>,
    hover: Retained<CALayer>,
    spinner: Option<Retained<CALayer>>,
    geo: Option<Geo>,
    job: u64,
    leaving: bool,
    /// When it began to leave.
    left_at: Option<std::time::Instant>,
    /// Where it is in points from the top left (before a back card's scale).
    frame: CGRect,
    shown: bool,
}

/// The cards of a window.
#[derive(Default)]
pub struct Notices {
    cards: Vec<Card>,
    /// The version of the messages the cards show.
    seen: Option<u64>,
    jobs: u64,
    /// Ticks of an older timer of a card that goes by itself end on their own.
    pub timer: u64,
    /// NFR-SEC-3: a card of a program's copy whose time ran out while the window could not be
    /// seen: its time starts again once it can (no timer meanwhile).
    pub unseen: Option<Banner>,
    pub press: bool,
    hovered: Option<(usize, Option<Hit>)>,
    dim: Option<Retained<CALayer>>,
    /// The parent layer's y goes down (its sublayers' too).
    flipped: bool,
    /// The look the cards were drawn in: another one (a theme, the appearance, the pixels of a
    /// point) draws them again.
    look: Option<(bool, [Rgba; 10], u64, u64)>,
}

/// What `drawn` and `sync` ask the window for: the card in front goes by itself, after this long.
pub struct Lasts {
    pub banner: Banner,
    pub after: Duration,
}

fn icon_of(b: &Banner) -> NoticeIcon {
    // FR-WIN-9: the card of the first start stays as an offer does, but tells, not offers.
    if b.topic == crate::draw::Topic::Welcome {
        return NoticeIcon::Info;
    }
    match b.kind {
        Kind::Error => NoticeIcon::Error,
        Kind::Warning => NoticeIcon::Warning,
        Kind::Security => NoticeIcon::Shield,
        Kind::Offer => NoticeIcon::Offer,
        Kind::Progress => NoticeIcon::Progress,
        Kind::Done => NoticeIcon::Done,
        Kind::Info => NoticeIcon::Info,
    }
}

/// The text of a card begins with a capital, as a sentence of its own.
fn capital(s: &str) -> String {
    let mut cs = s.chars();
    cs.next().map_or(String::new(), |c| c.to_uppercase().chain(cs).collect())
}

/// The title of a message that brings none of its own.
fn generic(kind: Kind) -> &'static str {
    match kind {
        Kind::Error => "Something went wrong",
        Kind::Warning => "Needs attention",
        Kind::Security => "For your safety",
        Kind::Offer => "Something new",
        Kind::Progress => "Working on it",
        Kind::Done => "Done",
        Kind::Info => "For your information",
    }
}

/// A card that stops all: without fermad nothing can be done.
fn stops_all(b: &Banner) -> bool {
    b.kind == Kind::Error && b.topic == Topic::Connection
}

fn color(r: f64, g: f64, b: f64, a: f64) -> CFRetained<CGColor> {
    CGColor::new_srgb(r, g, b, a)
}

fn number(v: f64) -> Retained<NSNumber> {
    NSNumber::new_f64(v)
}

fn animation(key: &str, from: f64, to: f64, secs: f64) -> Retained<CABasicAnimation> {
    let a = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(key)));
    let (f, t) = (number(from), number(to));
    // SAFETY: NSNumbers are the values a scalar key path animates.
    unsafe {
        a.setFromValue(Some(f.as_ref()));
        a.setToValue(Some(t.as_ref()));
    }
    a.setDuration(secs);
    a.setTimingFunction(Some(&ease()));
    a
}

/// Fast at first, settling softly, no overshoot: as a spring that is just damped enough.
fn ease() -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithControlPoints(0.2, 0.9, 0.25, 1.0)
}

fn still(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

fn moving(secs: f64, f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setAnimationDuration(secs);
    CATransaction::setAnimationTimingFunction(Some(&ease()));
    f();
    CATransaction::commit();
}

impl Notices {
    pub fn any(&self) -> bool {
        self.cards.iter().any(|c| c.shown && !c.leaving)
    }

    pub fn seen(&self) -> Option<u64> {
        self.seen
    }

    /// The cards follow the messages `visible` (front first) of version `version`: new ones
    /// are drawn on a thread of their own and come in when drawn (`drawn`); gone ones leave.
    /// `draw` starts the drawing of a card: (job, spec).
    pub fn sync(
        &mut self,
        visible: &[&Banner],
        version: u64,
        place: &Place,
        draw: &mut dyn FnMut(u64, NoticeSpec),
    ) -> Option<Lasts> {
        self.seen = Some(version);
        let front_before = self.front().map(|c| c.banner.clone());
        self.flipped = place.flipped;
        // Another look (theme, appearance): every card is drawn again.
        let mut ten = [place.card; 10];
        ten[1] = place.title;
        ten[2] = place.text;
        ten[3..].copy_from_slice(&place.colors);
        // The width a card may take is part of the look: a narrower window draws them anew.
        let room = (place.width - 2.0 * MARGIN).clamp(200.0, WIDE);
        let look = (place.dark, ten, place.scale.to_bits(), room.to_bits());
        if self.look != Some(look) {
            self.look = Some(look);
            for c in &mut self.cards {
                c.leaving = true;
                still(|| c.layer.removeFromSuperlayer());
            }
            self.cards.clear();
        }
        for c in &mut self.cards {
            if !c.leaving && !visible.contains(&&c.banner) {
                c.leaving = true;
                c.left_at = Some(std::time::Instant::now());
                leave(c, place);
            }
        }
        let mut order = Vec::new();
        for b in visible {
            if let Some(i) = self.cards.iter().position(|c| !c.leaving && c.banner == **b) {
                order.push(self.cards.remove(i));
                continue;
            }
            self.jobs += 1;
            let layer = CALayer::new();
            let hover = CALayer::new();
            still(|| {
                layer.setOpacity(0.0);
                layer.setZPosition(3.0);
                hover.setHidden(true);
                hover.setCornerRadius(7.0);
                let tint = if place.dark { color(1.0, 1.0, 1.0, 0.16) } else { color(0.0, 0.0, 0.0, 0.08) };
                hover.setBackgroundColor(Some(&tint));
                layer.addSublayer(&hover);
                place.parent.addSublayer(&layer);
            });
            order.push(Card {
                banner: (*b).clone(),
                layer,
                hover,
                spinner: None,
                left_at: None,
                geo: None,
                job: self.jobs,
                leaving: false,
                frame: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0)),
                shown: false,
            });
            let width = if stops_all(b) { WIDE } else { WIDTH }.min((place.width - 2.0 * MARGIN).max(200.0));
            // A long message that says no "what happened" first: a title of its kind, the
            // message under it, whole.
            let (title, body) = if b.text.is_empty() && b.title.chars().count() > 60 {
                (generic(b.kind).to_string(), b.title.clone())
            } else {
                (b.title.clone(), b.text.clone())
            };
            draw(
                self.jobs,
                NoticeSpec {
                    title: capital(&title),
                    body: capital(&body),
                    icon: icon_of(b),
                    status: place.colors[b.kind as usize],
                    dark: place.dark,
                    card: place.card,
                    title_color: place.title,
                    text_color: place.text,
                    buttons: b.actions.iter().map(|a| a.label().to_string()).collect(),
                    primary: !b.actions.is_empty(),
                    spare: b.actions.iter().position(|a| *a == BannerAction::WhatsNew),
                    close: !stops_all(b),
                    width,
                    scale: place.scale,
                },
            );
        }
        // Those leaving stay at the end until they are gone.
        order.extend(self.cards.drain(..).filter(|c| c.leaving));
        self.cards = order;
        // The light of a button goes with the pointer's next move; the cards may have moved.
        for c in &self.cards {
            still(|| c.hover.setHidden(true));
        }
        self.hovered = None;
        self.place(place, true);
        // Another card in front, already drawn, that goes by itself: its time starts now.
        let front = self.front().filter(|c| c.geo.is_some())?;
        let after = front.banner.kind.lasts()?;
        (front_before.as_ref() != Some(&front.banner)).then(|| Lasts { banner: front.banner.clone(), after })
    }

    fn front(&self) -> Option<&Card> {
        self.cards.iter().find(|c| !c.leaving)
    }

    /// The card in front stops all (fermad gone): no close button, Cmd+. leaves it.
    pub fn front_stops_all(&self) -> bool {
        self.front().is_some_and(|c| stops_all(&c.banner))
    }

    /// A card's picture is ready: it comes in. Returns the card in front when it goes by
    /// itself, for the window's one timer.
    pub fn drawn(
        &mut self,
        job: u64,
        pic: NoticePicture,
        spinner: Option<CFRetained<CGImage>>,
        place: &Place,
    ) -> Option<Lasts> {
        let c = self.cards.iter_mut().find(|c| c.job == job && !c.leaving)?;
        let (w, h) = (pic.width, pic.height);
        still(|| {
            // SAFETY: a CGImage is a Core Foundation object, toll-free an Objective-C object,
            // which is what CALayer.contents takes.
            let contents: &AnyObject = unsafe { &*(&*pic.image as *const CGImage).cast::<AnyObject>() };
            // SAFETY: a CGImage is a type CALayer.contents documents; the layer retains it.
            unsafe { c.layer.setContents(Some(contents)) };
            c.layer.setContentsScale(place.scale);
            c.layer.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)));
            // A shadow from its path: the render server draws it without looking at pixels.
            // SAFETY: no transform; the radius is under half of either side.
            let path = unsafe {
                CGPath::with_rounded_rect(
                    CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)),
                    14.0,
                    14.0,
                    std::ptr::null(),
                )
            };
            c.layer.setShadowPath(Some(&path));
            c.layer.setShadowColor(Some(&color(0.0, 0.0, 0.0, 1.0)));
            c.layer.setShadowOpacity(if place.dark { 0.45 } else { 0.18 });
            c.layer.setShadowRadius(16.0);
            c.layer.setShadowOffset(CGSize::new(0.0, if place.flipped { 6.0 } else { -6.0 }));
        });
        // A rect from the card's top in its own space: the card's y runs as its parent's (the
        // Metal layer of the view is flipped: y down, and so are its sublayers).
        let flipped = place.flipped;
        let up = |r: CGRect| {
            if flipped { r } else { CGRect::new(CGPoint::new(r.origin.x, h - r.origin.y - r.size.height), r.size) }
        };
        if let Some(img) = spinner {
            let s = CALayer::new();
            still(|| {
                // SAFETY: as above.
                let contents: &AnyObject = unsafe { &*(&*img as *const CGImage).cast::<AnyObject>() };
                // SAFETY: as for the card's own picture.
                unsafe { s.setContents(Some(contents)) };
                s.setContentsScale(place.scale);
                s.setFrame(up(pic.icon));
                c.layer.addSublayer(&s);
            });
            c.spinner = Some(s.clone());
            if !place.reduce_motion {
                let spin = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.rotation.z")));
                let by = number(if place.flipped { 2.0 } else { -2.0 } * std::f64::consts::PI);
                // SAFETY: an NSNumber for a scalar key path.
                unsafe { spin.setByValue(Some(by.as_ref())) };
                spin.setDuration(0.9);
                spin.setRepeatCount(f32::INFINITY);
                s.addAnimation_forKey(&spin, Some(&NSString::from_str("spin")));
            }
        }
        let lasts = c.banner.kind.lasts();
        if let Some(after) = lasts {
            // A line along the bottom shrinks to nothing: how long the card stays.
            let line = CALayer::new();
            let full = w - 2.0 * 14.0;
            still(|| {
                line.setAnchorPoint(CGPoint::new(0.0, 0.5));
                line.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(full, 2.0)));
                line.setPosition(CGPoint::new(14.0, if flipped { h - 1.5 } else { 1.5 }));
                line.setCornerRadius(1.0);
                let tint = if place.dark { color(1.0, 1.0, 1.0, 0.28) } else { color(0.0, 0.0, 0.0, 0.18) };
                line.setBackgroundColor(Some(&tint));
                line.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 2.0)));
                c.layer.addSublayer(&line);
            });
            let a = animation("bounds.size.width", full, 0.0, after.as_secs_f64());
            a.setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(0.0, 0.0, 1.0, 1.0)));
            line.addAnimation_forKey(&a, Some(&NSString::from_str("left")));
        }
        c.geo = Some(Geo { w, h, buttons: pic.buttons, close: pic.close });
        let banner = c.banner.clone();
        self.place(place, true);
        let front = self.cards.first().is_some_and(|f| f.banner == banner);
        lasts.filter(|_| front).map(|after| Lasts { banner, after })
    }

    /// Every card where it belongs: the front one over the line at the right (one that stops
    /// all in the middle, the grid dimmed), up to two behind it peeking out, smaller. Cards
    /// coming in rise and fade in; the others move there.
    pub fn place(&mut self, place: &Place, animate: bool) {
        let mut stop = false;
        let mut front_bottom = place.bottom;
        let live: Vec<usize> =
            (0..self.cards.len()).filter(|&i| !self.cards[i].leaving && self.cards[i].geo.is_some()).collect();
        for (k, &i) in live.iter().enumerate() {
            let c = &mut self.cards[i];
            let g = c.geo.as_ref().unwrap();
            if k == 0 {
                stop = stops_all(&c.banner);
                front_bottom = place.bottom;
            }
            let x = if stops_all(&c.banner) { (place.width - g.w) / 2.0 } else { place.width - MARGIN - g.w };
            let top = front_bottom + PEEK * k as f64 - g.h;
            c.frame = CGRect::new(CGPoint::new(x, top), CGSize::new(g.w, g.h));
            let y = if place.flipped { top } else { place.height - top - g.h };
            let center = CGPoint::new(x + g.w / 2.0, y + g.h / 2.0);
            let scale = 1.0 - 0.04 * k as f64;
            let opacity = 1.0 - 0.22 * k as f32;
            let z = 3.0 - 0.1 * k as f64;
            if !c.shown {
                c.shown = true;
                still(|| {
                    c.layer.setPosition(center);
                    c.layer.setTransform(CATransform3D::new_scale(scale, scale, 1.0));
                    c.layer.setZPosition(z);
                    c.layer.setOpacity(opacity);
                });
                if animate {
                    c.layer.addAnimation_forKey(
                        &animation("opacity", 0.0, f64::from(opacity), 0.3),
                        Some(&NSString::from_str("in")),
                    );
                    if !place.reduce_motion {
                        let rise = if place.flipped { 12.0 } else { -12.0 };
                        c.layer.addAnimation_forKey(
                            &animation("transform.translation.y", rise, 0.0, 0.35),
                            Some(&NSString::from_str("rise")),
                        );
                    }
                }
                continue;
            }
            let set = || {
                c.layer.setPosition(center);
                c.layer.setTransform(CATransform3D::new_scale(scale, scale, 1.0));
                c.layer.setZPosition(z);
                c.layer.setOpacity(opacity);
            };
            if animate && !place.reduce_motion { moving(0.3, set) } else { still(set) }
        }
        // Behind more than two: not shown until they come forward.
        for &i in live.iter().skip(3) {
            still(|| self.cards[i].layer.setOpacity(0.0));
        }
        self.dim(place, stop);
    }

    fn dim(&mut self, place: &Place, on: bool) {
        if !on && self.dim.is_none() {
            return;
        }
        let d = self.dim.get_or_insert_with(|| {
            let l = CALayer::new();
            still(|| {
                l.setZPosition(2.0);
                l.setOpacity(0.0);
                place.parent.addSublayer(&l);
            });
            l
        });
        let g = place.grid;
        let y = if place.flipped { g.origin.y } else { place.height - g.origin.y - g.size.height };
        let tint = if place.dark { color(0.0, 0.0, 0.0, 0.45) } else { color(1.0, 1.0, 1.0, 0.55) };
        still(|| {
            d.setFrame(CGRect::new(CGPoint::new(g.origin.x, y), g.size));
            d.setBackgroundColor(Some(&tint));
        });
        moving(0.25, || d.setOpacity(if on { 1.0 } else { 0.0 }));
    }

    /// Cards that have left are taken away, once their animation has run.
    pub fn reap(&mut self) {
        let done = |c: &Card| c.left_at.is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(240));
        self.cards.retain(|c| {
            if c.leaving && done(c) {
                still(|| c.layer.removeFromSuperlayer());
                return false;
            }
            true
        });
    }

    /// What the point (points from the top left) is on, front card first.
    pub fn hit(&self, x: f64, y: f64) -> Option<(usize, Hit)> {
        let inside = |r: CGRect, x: f64, y: f64| {
            x >= r.origin.x && x < r.origin.x + r.size.width && y >= r.origin.y && y < r.origin.y + r.size.height
        };
        for (i, c) in self.cards.iter().enumerate().filter(|(_, c)| !c.leaving && c.geo.is_some()).take(3) {
            if !inside(c.frame, x, y) {
                continue;
            }
            if i > 0 {
                return Some((i, Hit::Card));
            }
            let g = c.geo.as_ref().unwrap();
            let (cx, cy) = (x - c.frame.origin.x, y - c.frame.origin.y);
            if let Some(b) = g.buttons.iter().position(|r| inside(*r, cx, cy)) {
                return Some((i, Hit::Button(b)));
            }
            if g.close.is_some_and(|r| inside(r, cx, cy)) {
                return Some((i, Hit::Close));
            }
            return Some((i, Hit::Card));
        }
        None
    }

    /// The pointer moved to (x, y): the button under it lights up. True when it is over a
    /// button (the hand).
    pub fn hover(&mut self, at: Option<(f64, f64)>) -> bool {
        let now = at.and_then(|(x, y)| self.hit(x, y)).filter(|h| matches!(h.1, Hit::Button(_) | Hit::Close));
        let was = self.hovered.map(|(i, h)| (i, h.unwrap_or(Hit::Card)));
        if now == was {
            return now.is_some();
        }
        if let Some((i, _)) = was
            && let Some(c) = self.cards.get(i)
        {
            still(|| c.hover.setHidden(true));
        }
        self.hovered = now.map(|(i, h)| (i, Some(h)));
        if let Some((i, h)) = now
            && let Some(c) = self.cards.get(i)
            && let Some(g) = &c.geo
        {
            let r = match h {
                Hit::Button(b) => g.buttons[b],
                Hit::Close => g.close.unwrap(),
                Hit::Card => return false,
            };
            let up = if self.flipped {
                r
            } else {
                CGRect::new(CGPoint::new(r.origin.x, g.h - r.origin.y - r.size.height), r.size)
            };
            still(|| {
                c.hover.setFrame(up);
                c.hover.setCornerRadius(if h == Hit::Close { r.size.height / 2.0 } else { 7.0 });
                c.hover.setHidden(false);
            });
        }
        now.is_some()
    }

    /// The message of the card `i`.
    pub fn banner(&self, i: usize) -> Option<&Banner> {
        self.cards.get(i).map(|c| &c.banner)
    }

    /// For the tests: where Core Animation has the front card, the light of the button under the
    /// pointer and the spinner, in the parent's points (its own geometry, flips and all).
    pub fn rects(&self, parent: &CALayer) -> [Option<CGRect>; 3] {
        let Some(c) = self.cards.iter().find(|c| !c.leaving && c.geo.is_some()) else { return [None; 3] };
        let to = |l: &CALayer| l.convertRect_toLayer(l.bounds(), Some(parent));
        [Some(to(&c.layer)), (!c.hover.isHidden()).then(|| to(&c.hover)), c.spinner.as_deref().map(to)]
    }

    /// For the tests: the buttons of the front card, label and centre in points from the top
    /// left ("×" for the close button); none until it is drawn, whatever is seen behind it: only
    /// the front card takes a click ([`Self::hit`]).
    pub fn buttons(&self) -> Vec<(String, f64, f64)> {
        let Some((c, g)) = self.front().and_then(|c| Some((c, c.geo.as_ref()?))) else { return Vec::new() };
        let mid = |r: CGRect| {
            (c.frame.origin.x + r.origin.x + r.size.width / 2.0, c.frame.origin.y + r.origin.y + r.size.height / 2.0)
        };
        let mut out: Vec<(String, f64, f64)> = c
            .banner
            .actions
            .iter()
            .zip(&g.buttons)
            .filter(|(_, r)| r.size.width > 0.0)
            .map(|(a, r)| (a.label().to_string(), mid(*r).0, mid(*r).1))
            .collect();
        if let Some(r) = g.close {
            out.push(("×".into(), mid(r).0, mid(r).1));
        }
        out
    }
}

/// A card goes: down a little as it fades.
fn leave(c: &Card, place: &Place) {
    let from = f64::from(c.layer.opacity());
    still(|| c.layer.setOpacity(0.0));
    c.layer.addAnimation_forKey(&animation("opacity", from, 0.0, 0.2), Some(&NSString::from_str("out")));
    if !place.reduce_motion {
        let down = if place.flipped { 8.0 } else { -8.0 };
        let a = animation("transform.translation.y", 0.0, down, 0.2);
        // SAFETY: a constant string of QuartzCore, set when the framework loads.
        a.setFillMode(unsafe { objc2_quartz_core::kCAFillModeForwards });
        a.setRemovedOnCompletion(false);
        c.layer.addAnimation_forKey(&a, Some(&NSString::from_str("down")));
    }
}

/// Draws a card off the main thread; `done` gets its picture (and a spinner's) there.
pub fn draw_off_main(
    spec: NoticeSpec,
    done: impl FnOnce(Option<(NoticePicture, Option<CFRetained<CGImage>>)>) + Send + 'static,
) {
    let _ = std::thread::Builder::new().name("ferma-notice".into()).spawn(move || {
        let spinner =
            (spec.icon == NoticeIcon::Progress).then(|| spinner_picture(spec.status, 28.0, spec.scale)).flatten();
        done(notice_picture(&spec).map(|p| (p, spinner)));
    });
}
