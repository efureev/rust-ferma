//! FR-TAB-18: the signs of agents in their tabs: the marks of their makers, as their own sites
//! show them, in one size. Drawn as paths: sharp at every scale, in the colours of the theme.

use objc2_core_foundation::{CGFloat, CGPoint};
use objc2_core_graphics::{CGColorSpace, CGContext, CGGradient, CGGradientDrawingOptions};

use crate::Rgba;
use crate::notice::rgb;

/// A sign is drawn in a square of so many points.
pub(crate) const SIZE: f64 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentSign {
    Claude,
    Codex,
    OpenCode,
    Copilot,
    Gemini,
    Antigravity,
    Cursor,
    Qwen,
    Kimi,
    Grok,
}

/// How a part is filled; the numbers are of the sign's inks, which the window chooses.
enum Fill {
    Ink(usize),
    /// An ink at this strength.
    Faint(usize, f64),
    /// From one ink to the next, at these shares of the way down.
    Down(&'static [f64]),
    /// The same, from left to right.
    Across(&'static [f64]),
}

/// An outline in the square, y down: `M x y`, `L x y`, `C x y x y x y`, `Z`; where it crosses
/// itself, holes are by the even-odd rule when `holes` says so.
struct Part {
    path: &'static str,
    holes: bool,
    fill: Fill,
}

const fn part(path: &'static str, fill: Fill) -> Part {
    Part { path, holes: false, fill }
}

fn parts(sign: AgentSign) -> &'static [Part] {
    match sign {
        AgentSign::Claude => const { &[Part { path: CRAB, holes: true, fill: Fill::Ink(0) }] },
        AgentSign::Codex => const { &[part(CODEX, Fill::Ink(0))] },
        AgentSign::OpenCode => {
            const { &[Part { path: OPENCODE, holes: true, fill: Fill::Ink(0) }, part(OPENCODE_SHADE, Fill::Faint(0, 0.4))] }
        }
        AgentSign::Copilot => const { &[part(COPILOT, Fill::Ink(0))] },
        AgentSign::Gemini => const { &[Part { path: GEMINI, holes: true, fill: Fill::Across(&[0.0, 0.6, 1.0]) }] },
        AgentSign::Antigravity => const { &[part(ANTIGRAVITY, Fill::Down(&[0.0, 0.22, 0.45, 0.68]))] },
        AgentSign::Cursor => const { &[part(CURSOR, Fill::Ink(0))] },
        AgentSign::Qwen => const { &[part(QWEN, Fill::Ink(0))] },
        AgentSign::Kimi => const { &[part(KIMI_K, Fill::Ink(0)), part(KIMI_DOT, Fill::Ink(1))] },
        AgentSign::Grok => const { &[part(GROK, Fill::Ink(0))] },
    }
}

/// How many inks the sign takes.
pub fn inks(sign: AgentSign) -> usize {
    parts(sign)
        .iter()
        .map(|p| match p.fill {
            Fill::Ink(i) | Fill::Faint(i, _) => i + 1,
            Fill::Down(at) | Fill::Across(at) => at.len(),
        })
        .max()
        .unwrap_or(0)
}

/// The sign from `x` on, its middle at the height `y` (Core Graphics: up). Both are whole points:
/// what is made of squares is sharp at one pixel a point too.
pub(crate) fn draw(c: &CGContext, sign: AgentSign, x: f64, y: f64, with: &[Rgba]) -> Option<()> {
    let ink = |i: usize| with.get(i).copied();
    for p in parts(sign) {
        CGContext::save_g_state(Some(c));
        CGContext::translate_ctm(Some(c), x, y + SIZE / 2.0);
        CGContext::scale_ctm(Some(c), 1.0, -1.0);
        outline(c, p.path);
        let (color, strength) = match p.fill {
            Fill::Ink(i) => (ink(i), 1.0),
            Fill::Faint(i, a) => (ink(i), a),
            Fill::Down(at) | Fill::Across(at) => {
                if p.holes {
                    CGContext::eo_clip(Some(c));
                } else {
                    CGContext::clip(Some(c));
                }
                let end = if matches!(p.fill, Fill::Down(_)) { (0.0, SIZE) } else { (SIZE, 0.0) };
                gradient(c, with.get(..at.len())?, at, end)?;
                CGContext::restore_g_state(Some(c));
                continue;
            }
        };
        let k = rgb(color?, strength);
        CGContext::set_rgb_fill_color(Some(c), k[0], k[1], k[2], k[3]);
        if p.holes {
            CGContext::eo_fill_path(Some(c));
        } else {
            CGContext::fill_path(Some(c));
        }
        CGContext::restore_g_state(Some(c));
    }
    Some(())
}

fn gradient(c: &CGContext, inks: &[Rgba], at: &[f64], end: (f64, f64)) -> Option<()> {
    let parts: Vec<CGFloat> = inks.iter().flat_map(|&i| rgb(i, 1.0)).collect();
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: four components and one place for each of `at.len()` colours, read in the call.
    let g = unsafe {
        CGGradient::with_color_components(Some(&space), parts.as_ptr(), at.as_ptr(), at.len().min(inks.len()))
    }?;
    let all = CGGradientDrawingOptions::DrawsBeforeStartLocation | CGGradientDrawingOptions::DrawsAfterEndLocation;
    let (from, to) = (CGPoint { x: 0.0, y: 0.0 }, CGPoint { x: end.0, y: end.1 });
    CGContext::draw_linear_gradient(Some(c), Some(&g), from, to, all);
    Some(())
}

/// The path of the context, from one of the outlines here.
fn outline(c: &CGContext, path: &str) {
    let mut words = path.split_ascii_whitespace();
    CGContext::begin_path(Some(c));
    while let Some(w) = words.next() {
        let mut n = || words.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN);
        match w {
            "M" => CGContext::move_to_point(Some(c), n(), n()),
            "L" => CGContext::add_line_to_point(Some(c), n(), n()),
            "C" => CGContext::add_curve_to_point(Some(c), n(), n(), n(), n(), n(), n()),
            _ => CGContext::close_path(Some(c)),
        }
    }
}

/// The crab of Claude Code: its body and claws, four legs, two eyes.
const CRAB: &str = "M 2 2 L 12 2 L 12 6 L 14 6 L 14 8 L 12 8 L 12 12 L 11 12 L 11 10 L 10 10 L 10 12 L 9 12 L 9 10 \
    L 5 10 L 5 12 L 4 12 L 4 10 L 3 10 L 3 12 L 2 12 L 2 8 L 0 8 L 0 6 L 2 6 Z \
    M 4 4 L 5 4 L 5 6 L 4 6 Z M 9 4 L 10 4 L 10 6 L 9 6 Z";
/// opencode.ai/brand: a frame and the shade in the lower part of its hole; half points, as near
/// to its shares as is sharp at two pixels a point.
const OPENCODE: &str = "M 2 1 L 12 1 L 12 13 L 2 13 Z M 4.5 3.5 L 9.5 3.5 L 9.5 10.5 L 4.5 10.5 Z";
const OPENCODE_SHADE: &str = "M 4.5 6 L 9.5 6 L 9.5 10.5 L 4.5 10.5 Z";
/// openai.com/codex: the blossom of OpenAI.
const CODEX: &str = "M 5.37 5.11 L 5.37 3.79 C 5.37 3.68 5.41 3.6 5.51 3.54 L 8.16 2.02 C 8.52 1.81 8.95 1.71 9.39 1.71 C 11.06 \
    1.71 12.11 3 12.11 4.38 C 12.11 4.47 12.11 4.59 12.1 4.7 L 9.35 3.09 C 9.19 2.99 9.02 2.99 8.85 3.09 L 5.37 \
    5.11 Z M 11.56 10.25 L 11.56 7.1 C 11.56 6.9 11.47 6.76 11.31 6.67 L 7.83 4.64 L 8.96 3.99 C 9.06 3.93 9.14 \
    3.93 9.24 3.99 L 11.89 5.52 C 12.65 5.96 13.17 6.9 13.17 7.82 C 13.17 8.87 12.54 9.84 11.56 10.25 L 11.56 \
    10.25 Z M 4.55 7.47 L 3.41 6.81 C 3.32 6.75 3.27 6.67 3.27 6.56 L 3.27 3.5 C 3.27 2.02 4.41 0.9 5.95 0.9 C \
    6.54 0.9 7.08 1.09 7.53 1.44 L 4.8 3.02 C 4.63 3.12 4.55 3.25 4.55 3.45 L 4.55 7.47 L 4.55 7.47 Z M 7 8.89 L \
    5.37 7.97 L 5.37 6.03 L 7 5.11 L 8.63 6.03 L 8.63 7.97 L 7 8.89 Z M 8.05 13.11 C 7.46 13.11 6.92 12.91 6.47 \
    12.56 L 9.2 10.98 C 9.37 10.89 9.45 10.75 9.45 10.55 L 9.45 6.53 L 10.6 7.19 C 10.7 7.25 10.74 7.33 10.74 \
    7.44 L 10.74 10.5 C 10.74 11.98 9.59 13.11 8.05 13.11 L 8.05 13.11 Z M 4.76 10.01 L 2.11 8.48 C 1.35 8.04 \
    0.83 7.1 0.83 6.18 C 0.83 5.11 1.47 4.16 2.46 3.75 L 2.46 6.92 C 2.46 7.11 2.54 7.25 2.71 7.35 L 6.17 9.36 L \
    5.04 10.01 C 4.94 10.07 4.86 10.07 4.76 10.01 Z M 4.61 12.29 C 3.04 12.29 1.89 11.11 1.89 9.65 C 1.89 9.54 \
    1.9 9.43 1.91 9.32 L 4.65 10.9 C 4.81 11 4.98 11 5.15 10.9 L 8.63 8.89 L 8.63 10.21 C 8.63 10.32 8.59 10.4 \
    8.49 10.46 L 5.84 11.98 C 5.48 12.19 5.05 12.29 4.61 12.29 Z M 8.05 13.94 C 9.73 13.94 11.13 12.74 11.45 \
    11.16 C 13 10.76 14 9.3 14 7.82 C 14 6.85 13.58 5.9 12.83 5.22 C 12.9 4.93 12.95 4.64 12.95 4.35 C 12.95 \
    2.37 11.34 0.88 9.48 0.88 C 9.1 0.88 8.74 0.94 8.38 1.06 C 7.76 0.45 6.9 0.06 5.95 0.06 C 4.27 0.06 2.87 \
    1.26 2.55 2.84 C 1 3.24 0 4.7 0 6.18 C 0 7.15 0.42 8.1 1.17 8.78 C 1.1 9.07 1.05 9.36 1.05 9.65 C 1.05 11.63 \
    2.66 13.12 4.52 13.12 C 4.9 13.12 5.26 13.06 5.62 12.94 C 6.24 13.55 7.1 13.94 8.05 13.94 Z";
/// Octicons of GitHub, copilot-16.
const COPILOT: &str = "M 7 13.14 C 3.01 13.14 0.11 10.59 0 9.86 L 0 8.16 C 0.07 7.61 0.59 6.68 1.39 6.35 C 1.4 6.29 1.41 6.22 1.42 \
    6.16 C 1.45 6 1.47 5.82 1.53 5.62 C 1.36 5.18 1.31 4.67 1.31 4.17 C 1.31 3.41 1.42 2.63 1.92 2 C 2.42 1.36 \
    3.22 1.02 4.3 0.9 C 5.35 0.78 6.28 0.93 6.87 1.57 C 6.92 1.61 6.96 1.66 7 1.71 C 7.03 1.66 7.08 1.61 7.12 \
    1.57 C 7.72 0.93 8.64 0.78 9.7 0.9 C 10.77 1.02 11.57 1.36 12.08 2 C 12.58 2.63 12.69 3.41 12.69 4.17 C \
    12.69 4.67 12.64 5.18 12.47 5.62 C 12.52 5.82 12.55 6 12.58 6.16 C 12.59 6.22 12.6 6.29 12.61 6.35 C 13.42 \
    6.69 13.94 7.64 14 8.18 L 14 9.82 C 14 10.49 11.07 13.14 7 13.14 Z M 7 11.84 C 8.99 11.84 11.01 10.87 11.37 \
    10.59 L 11.37 6.86 L 11.35 6.76 C 10.93 6.95 10.41 7.02 9.84 7.02 C 8.84 7.02 8.04 6.73 7.47 6.15 C 7.28 \
    5.96 7.13 5.74 7 5.5 C 6.87 5.74 6.71 5.96 6.52 6.15 C 5.96 6.73 5.16 7.02 4.15 7.02 C 3.58 7.02 3.07 6.95 \
    2.64 6.76 L 2.62 6.86 L 2.62 10.59 C 2.99 10.87 5 11.84 7 11.84 Z M 5.92 2.46 C 5.75 2.28 5.36 2.1 4.44 2.2 \
    C 3.55 2.3 3.15 2.55 2.95 2.81 C 2.73 3.09 2.62 3.5 2.62 4.17 C 2.62 4.87 2.74 5.2 2.89 5.37 C 3.03 5.53 \
    3.35 5.7 4.15 5.7 C 4.9 5.7 5.33 5.5 5.59 5.23 C 5.86 4.95 6.05 4.51 6.13 3.87 C 6.23 3.06 6.1 2.65 5.92 \
    2.46 Z M 9.55 2.2 C 8.64 2.1 8.25 2.28 8.08 2.46 C 7.9 2.65 7.77 3.06 7.87 3.87 C 7.95 4.51 8.13 4.95 8.41 \
    5.23 C 8.67 5.5 9.1 5.7 9.84 5.7 C 10.65 5.7 10.96 5.53 11.11 5.37 C 11.26 5.2 11.37 4.87 11.37 4.17 C 11.37 \
    3.5 11.27 3.09 11.05 2.81 C 10.85 2.55 10.44 2.3 9.55 2.2 Z M 5.47 7.89 C 5.83 7.89 6.12 8.19 6.12 8.55 L \
    6.12 9.86 C 6.12 10.22 5.83 10.52 5.47 10.52 C 5.11 10.52 4.81 10.22 4.81 9.86 L 4.81 8.55 C 4.81 8.19 5.11 \
    7.89 5.47 7.89 Z M 9.19 8.55 L 9.19 9.86 C 9.19 10.22 8.89 10.52 8.53 10.52 C 8.17 10.52 7.87 10.22 7.87 \
    9.86 L 7.87 8.55 C 7.87 8.19 8.17 7.89 8.53 7.89 C 8.89 7.89 9.19 8.19 9.19 8.55 Z";
/// geminicli.com: a window with a prompt.
const GEMINI: &str = "M 9.8 6.04 L 9.8 8.3 L 4.22 10.98 L 4.22 9.35 L 8.74 7.17 L 4.22 5 L 4.22 3.36 L 9.8 6.04 Z M 11.44 0 C \
    12.85 0 14 1.15 14 2.56 L 14 11.44 C 14 12.85 12.85 14 11.44 14 L 2.56 14 C 1.15 14 0 12.85 0 11.44 L 0 2.56 \
    C 0 1.15 1.15 0 2.56 0 L 11.44 0 Z M 2.48 0.84 C 1.58 0.84 0.84 1.58 0.84 2.48 L 0.84 11.52 C 0.84 12.42 \
    1.58 13.16 2.48 13.16 L 11.52 13.16 C 12.42 13.16 13.16 12.42 13.16 11.52 L 13.16 2.48 C 13.16 1.58 12.42 \
    0.84 11.52 0.84 L 2.48 0.84 Z";
/// antigravity.google.
const ANTIGRAVITY: &str = "M 12.69 13.16 C 13.47 13.74 14.64 13.35 13.57 12.28 C 10.34 9.15 11.03 0.55 7.02 0.55 C 3.02 0.55 3.7 9.15 \
    0.48 12.28 C -0.7 13.45 0.57 13.74 1.35 13.16 C 4.38 11.1 4.19 7.49 7.02 7.49 C 9.85 7.49 9.66 11.1 12.69 \
    13.16 Z";
/// cursor.com/brand: the cube.
const CURSOR: &str = "M 12.9 3.31 L 7.29 0.08 C 7.11 -0.03 6.89 -0.03 6.71 0.08 L 1.1 3.31 C 0.95 3.4 0.86 3.56 0.86 3.74 L 0.86 \
    10.26 C 0.86 10.44 0.95 10.6 1.1 10.69 L 6.71 13.92 C 6.89 14.03 7.11 14.03 7.29 13.92 L 12.9 10.69 C 13.05 \
    10.6 13.14 10.44 13.14 10.26 L 13.14 3.74 C 13.14 3.56 13.05 3.4 12.9 3.31 Z M 12.54 4 L 7.13 13.37 C 7.1 \
    13.43 7 13.41 7 13.33 L 7 7.2 C 7 7.08 6.93 6.96 6.83 6.9 L 1.51 3.83 C 1.45 3.8 1.48 3.7 1.55 3.7 L 12.37 \
    3.7 C 12.52 3.7 12.62 3.87 12.54 4 L 12.54 4 Z";
/// qwen.ai.
const QWEN: &str = "M 11.62 1.65 L 8.17 1.65 C 8.17 1.5 8.13 1.35 8.06 1.22 L 7.6 0.42 C 7.45 0.16 7.17 0 6.86 0 L 5.94 0 C 5.64 \
    0 5.36 0.16 5.21 0.42 L 3.79 2.87 C 3.64 3.13 3.64 3.45 3.79 3.72 L 4.26 4.52 C 4.41 4.78 4.69 4.94 4.99 \
    4.94 L 11.62 4.94 C 11.92 4.94 12.2 4.78 12.35 4.52 L 12.81 3.72 C 12.96 3.45 12.96 3.13 12.81 2.87 L 12.35 \
    2.07 C 12.2 1.81 11.92 1.65 11.62 1.65 Z M 0.23 5.78 L 1.95 8.76 C 1.83 8.84 1.72 8.94 1.64 9.07 L 1.18 9.87 \
    C 1.03 10.13 1.03 10.46 1.18 10.72 L 1.64 11.52 C 1.8 11.78 2.08 11.94 2.38 11.94 L 5.2 11.94 C 5.51 11.94 \
    5.79 11.78 5.94 11.52 L 6.4 10.72 C 6.55 10.46 6.55 10.13 6.4 9.87 L 3.09 4.13 C 2.93 3.87 2.65 3.71 2.35 \
    3.71 L 1.43 3.71 C 1.13 3.71 0.85 3.87 0.69 4.13 L 0.23 4.93 C 0.08 5.19 0.08 5.52 0.23 5.78 M 9.5 13.58 L \
    11.22 10.59 C 11.35 10.66 11.5 10.71 11.65 10.71 L 12.57 10.71 C 12.87 10.71 13.15 10.55 13.31 10.28 L 13.77 \
    9.48 C 13.92 9.22 13.92 8.9 13.77 8.64 L 12.35 6.19 C 12.2 5.93 11.92 5.77 11.62 5.77 L 10.7 5.77 C 10.39 \
    5.77 10.11 5.93 9.96 6.19 L 6.65 11.93 C 6.5 12.19 6.5 12.51 6.65 12.78 L 7.11 13.58 C 7.26 13.84 7.54 14 \
    7.85 14 L 8.77 14 C 9.07 14 9.35 13.84 9.5 13.58 Z";
/// kimi.com: the dot, then the letter.
const KIMI_DOT: &str = "M 12.7 0.26 C 13.42 0.26 14 0.84 14 1.56 C 14 2.27 13.42 2.85 12.7 2.85 L 11.56 2.85 C 11.52 2.85 11.48 2.84 \
    11.45 2.81 C 11.42 2.78 11.41 2.74 11.41 2.7 L 11.41 1.56 C 11.41 0.84 11.99 0.26 12.7 0.26 Z";
const KIMI_K: &str = "M 5.44 7.81 L 10.33 2.95 C 10.42 2.86 10.37 2.68 10.25 2.68 L 7.62 2.68 C 7.59 2.68 7.56 2.69 7.54 2.71 L \
    2.27 7.94 C 2.18 8.02 2.06 7.95 2.06 7.82 L 2.06 2.83 C 2.06 2.75 2.01 2.68 1.94 2.68 L 0.13 2.68 C 0.06 \
    2.68 0 2.75 0 2.83 L 0 13.59 C 0 13.67 0.06 13.74 0.13 13.74 L 1.94 13.74 C 2.01 13.74 2.06 13.67 2.06 13.59 \
    L 2.06 11.4 C 2.06 11.35 2.08 11.3 2.11 11.28 L 3.74 9.65 C 3.78 9.61 3.84 9.61 3.88 9.64 L 8.25 12.85 C \
    8.95 13.33 9.75 13.62 10.58 13.72 C 10.65 13.73 10.72 13.66 10.72 13.56 L 10.72 11.5 C 10.72 11.42 10.67 \
    11.36 10.61 11.35 C 10.12 11.27 9.65 11.08 9.24 10.8 L 5.46 8.07 C 5.38 8.01 5.37 7.88 5.44 7.81 Z";
/// docs.grok.com.
const GROK: &str = "M 5.41 8.91 L 10.06 5.47 C 10.29 5.3 10.62 5.36 10.72 5.63 C 11.3 7.01 11.04 8.67 9.9 9.81 C 8.76 10.95 7.18 \
    11.2 5.73 10.63 L 4.15 11.36 C 6.42 12.91 9.17 12.53 10.9 10.81 C 12.26 9.44 12.68 7.57 12.29 5.89 L 12.29 \
    5.9 C 11.72 3.43 12.43 2.44 13.9 0.42 C 13.93 0.38 13.97 0.33 14 0.28 L 12.07 2.21 L 12.07 2.2 L 5.41 8.91 M \
    4.45 9.74 C 2.82 8.19 3.1 5.78 4.49 4.39 C 5.52 3.36 7.2 2.94 8.67 3.55 L 10.25 2.83 C 9.96 2.62 9.6 2.4 \
    9.18 2.24 C 7.29 1.46 5.03 1.85 3.49 3.39 C 2.01 4.87 1.55 7.14 2.35 9.08 C 2.94 10.53 1.97 11.56 0.98 12.6 \
    C 0.63 12.96 0.28 13.33 0 13.72 L 4.45 9.74";

#[cfg(test)]
pub(crate) const ALL: [AgentSign; 10] = [
    AgentSign::Claude,
    AgentSign::Codex,
    AgentSign::OpenCode,
    AgentSign::Copilot,
    AgentSign::Gemini,
    AgentSign::Antigravity,
    AgentSign::Cursor,
    AgentSign::Qwen,
    AgentSign::Kimi,
    AgentSign::Grok,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_outline_is_whole_and_fills_the_square() {
        for sign in ALL {
            let (mut low, mut high) = (f64::MAX, f64::MIN);
            for p in parts(sign) {
                let mut words = p.path.split_ascii_whitespace();
                assert_eq!(words.clone().next(), Some("M"), "{sign:?}");
                while let Some(w) = words.next() {
                    let n = match w {
                        "M" | "L" => 2,
                        "C" => 6,
                        "Z" => 0,
                        w => panic!("{sign:?}: {w}"),
                    };
                    for i in 0..n {
                        let v: f64 = words.next().unwrap().parse().unwrap();
                        // Where a line ends is in the square; a handle of a curve may be beside it.
                        let beside = if i + 2 < n { 1.0 } else { 0.02 };
                        assert!((-beside..=SIZE + beside).contains(&v), "{sign:?}: {v}");
                        (low, high) = (low.min(v), high.max(v));
                    }
                }
            }
            assert!(high - low >= 11.9, "{sign:?}: {low}..{high}");
        }
    }
}
