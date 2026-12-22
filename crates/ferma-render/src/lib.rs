//! Metal renderer (docs/architecture.md, section 6.3). The caller describes a
//! frame as rectangles and text in cell coordinates; glyphs are rasterized once
//! by CoreText into atlases and drawn as instanced quads in one render pass.
#![allow(unsafe_code)]

mod boxes;
mod font;
pub mod notice;
pub mod palette;
pub mod png;
pub mod signs;
pub mod tabbar;

use std::collections::HashMap;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::{
    MTLBlendFactor, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLCreateSystemDefaultDevice, MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType,
    MTLPurgeableState, MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResource, MTLResourceOptions, MTLSize, MTLStorageMode, MTLStoreAction, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

pub use font::{BOLD, Fonts, ITALIC, monospaced_families};

const SHADER: &str = include_str!("shader.metal");

/// The shader compiled at build time (build.rs). Compiling the source at start
/// costs the window about 100 MB of peak memory that malloc keeps afterwards.
#[cfg(ferma_metallib)]
const METALLIB: Option<&[u8]> = Some(include_bytes!(concat!(env!("OUT_DIR"), "/shader.metallib")));
#[cfg(not(ferma_metallib))]
const METALLIB: Option<&[u8]> = None;

/// A colour as red, green, blue, alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba([r, g, b, 255])
    }
}

/// The shape of an underline (FR-VT-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Instance {
    rect: [f32; 4],
    uv: [u16; 4],
    color: [u8; 4],
    mode: u32,
}

const _: () = assert!(std::mem::size_of::<Instance>() == 32);

#[derive(Clone, Copy, Debug)]
struct Glyph {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    left: i16,
    top: i16,
    colored: bool,
}

/// Rows of glyphs packed left to right.
struct Shelf {
    size: usize,
    x: usize,
    y: usize,
    row_h: usize,
}

impl Shelf {
    fn new(size: usize) -> Shelf {
        Shelf { size, x: 0, y: 0, row_h: 0 }
    }

    fn place(&mut self, w: usize, h: usize) -> Option<(usize, usize)> {
        if w > self.size || h > self.size {
            return None;
        }
        if self.x + w > self.size {
            self.x = 0;
            self.y += self.row_h;
            self.row_h = 0;
        }
        if self.y + h > self.size {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w;
        self.row_h = self.row_h.max(h);
        Some(at)
    }
}

type Device = ProtocolObject<dyn MTLDevice>;
type Texture = ProtocolObject<dyn MTLTexture>;
type Buffer = ProtocolObject<dyn MTLBuffer>;
type Pipeline = ProtocolObject<dyn MTLRenderPipelineState>;
type CommandBuffer = ProtocolObject<dyn MTLCommandBuffer>;

/// The drawable size of a resting layer (`Renderer::rest`).
const PIXEL: objc2_core_foundation::CGSize = objc2_core_foundation::CGSize { width: 1.0, height: 1.0 };

const MASK_START: usize = 1024;
const COLOR_START: usize = 512;
const ATLAS_MAX: usize = 4096;
/// Distinct clusters cached before the cache and atlases start over.
const MAX_CLUSTERS: usize = 4096;
const MAX_CLUSTER_BYTES: usize = 64;

pub struct Renderer {
    device: Retained<Device>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<Pipeline>,
    /// Underlines of a shape (FR-VT-3): made with the first of them, None when that failed.
    line_pipeline: Option<Option<Retained<Pipeline>>>,
    library: Retained<ProtocolObject<dyn MTLLibrary>>,
    mask: Retained<Texture>,
    color: Retained<Texture>,
    mask_shelf: Shelf,
    color_shelf: Shelf,
    chars: HashMap<(char, u8), Option<Glyph>>,
    clusters: HashMap<Box<str>, [Option<Option<Glyph>>; 4]>,
    /// Cells with a cluster in this frame.
    clusters_drawn: usize,
    fonts: Fonts,
    font_name: String,
    font_size: f32,
    scale: f32,
    backgrounds: Vec<Instance>,
    glyphs: Vec<Instance>,
    /// Underlines of a shape, over the text and under the overlays.
    lines: Vec<Instance>,
    overlays: Vec<Instance>,
    buffers: [Option<(Retained<Buffer>, usize)>; 2],
    in_flight: [Option<Retained<CommandBuffer>>; 2],
    next: usize,
    clear: Rgba,
    /// The atlas started over during this frame: glyphs queued before it point
    /// at old places, so the caller draws the frame once more.
    atlas_reset: bool,
    /// At rest (NFR-MEM-5): the atlases and instance buffers are volatile until
    /// the next frame begins.
    resting: bool,
    /// The drawable size of the layer before a rest shrank it.
    shrunk: Option<objc2_core_foundation::CGSize>,
    /// The system emptied an atlas since the last frame began: the glyphs queued
    /// for it point at lost pixels until the next `begin`.
    stale: bool,
    origin: (f32, f32),
    width: f32,
    height: f32,
}

fn new_texture(device: &Device, format: MTLPixelFormat, size: usize) -> Option<Retained<Texture>> {
    // SAFETY: a plain 2D texture descriptor; sizes are within Metal's limits (<= 4096).
    unsafe {
        let d =
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, size, size, false);
        d.setUsage(MTLTextureUsage::ShaderRead);
        device.newTextureWithDescriptor(&d)
    }
}

/// A pipeline of the vertex function and fragment function `fragment`: premultiplied colours
/// blended over what is there.
fn new_pipeline(
    device: &Device,
    library: &ProtocolObject<dyn MTLLibrary>,
    fragment: &str,
) -> Result<Retained<Pipeline>, String> {
    let vs = library.newFunctionWithName(&NSString::from_str("vs")).ok_or("no vertex function")?;
    let fs = library.newFunctionWithName(&NSString::from_str(fragment)).ok_or("no fragment function")?;
    let desc = MTLRenderPipelineDescriptor::new();
    desc.setVertexFunction(Some(&vs));
    desc.setFragmentFunction(Some(&fs));
    // SAFETY: index 0 always exists in the colour attachment array.
    let att = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
    att.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    att.setBlendingEnabled(true);
    att.setSourceRGBBlendFactor(MTLBlendFactor::One);
    att.setSourceAlphaBlendFactor(MTLBlendFactor::One);
    att.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    att.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
    device
        .newRenderPipelineStateWithDescriptor_error(&desc)
        .map_err(|e| format!("pipeline: {}", e.localizedDescription()))
}

fn region(x: usize, y: usize, w: usize, h: usize) -> MTLRegion {
    MTLRegion { origin: MTLOrigin { x, y, z: 0 }, size: MTLSize { width: w, height: h, depth: 1 } }
}

impl Renderer {
    /// `font` and `size` (points) as configured; `scale` is the backing scale factor.
    pub fn new(font: &str, size: f32, scale: f32) -> Result<Renderer, String> {
        let device = MTLCreateSystemDefaultDevice().ok_or("no Metal device")?;
        let queue = device.newCommandQueue().ok_or("no command queue")?;
        let library = match METALLIB {
            Some(bytes) => device.newLibraryWithData_error(&dispatch2::DispatchData::from_static_bytes(bytes)),
            None => device.newLibraryWithSource_options_error(&NSString::from_str(SHADER), None),
        }
        .map_err(|e| format!("shader: {}", e.localizedDescription()))?;
        let pipeline = new_pipeline(&device, &library, "fs")?;
        let mask = new_texture(&device, MTLPixelFormat::R8Unorm, MASK_START).ok_or("no texture")?;
        let color = new_texture(&device, MTLPixelFormat::BGRA8Unorm, COLOR_START).ok_or("no texture")?;
        Ok(Renderer {
            device,
            queue,
            pipeline,
            line_pipeline: None,
            library,
            mask,
            color,
            mask_shelf: Shelf::new(MASK_START),
            color_shelf: Shelf::new(COLOR_START),
            chars: HashMap::new(),
            clusters: HashMap::new(),
            clusters_drawn: 0,
            fonts: Fonts::load(font, size, scale),
            font_name: font.to_string(),
            font_size: size,
            scale,
            backgrounds: Vec::new(),
            glyphs: Vec::new(),
            lines: Vec::new(),
            overlays: Vec::new(),
            buffers: [None, None],
            in_flight: [None, None],
            next: 0,
            clear: Rgba::rgb(0, 0, 0),
            atlas_reset: false,
            resting: false,
            shrunk: None,
            stale: false,
            origin: (0.0, 0.0),
            width: 1.0,
            height: 1.0,
        })
    }

    /// Changes the font or the screen scale; the glyph cache starts over.
    pub fn set_font(&mut self, font: &str, size: f32, scale: f32) {
        if font == self.font_name && size == self.font_size && scale == self.scale {
            return;
        }
        self.fonts = Fonts::load(font, size, scale);
        self.font_name = font.to_string();
        self.font_size = size;
        self.scale = scale;
        self.reset_atlas(MASK_START, COLOR_START);
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Cell size in pixels.
    /// The cursor as a picture for a Core Animation layer of its own (FR-VT-11,
    /// NFR-IDLE-2): a `w` x `h` pixel block of `bg`; with `glyph`, its text in that
    /// colour where a frame draws the text of the cell, so a block cursor shows the
    /// character under it exactly as the frame would.
    pub fn cursor_picture(
        &self,
        w: usize,
        h: usize,
        bg: Rgba,
        glyph: Option<(&str, u8, Rgba)>,
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
        use objc2_core_graphics::{
            CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData,
            CGColorSpace, CGImageAlphaInfo, CGImageByteOrderInfo,
        };
        if w == 0 || h == 0 || w > 1024 || h > 1024 {
            return None;
        }
        let space = CGColorSpace::new_device_rgb()?;
        // Premultiplied BGRA in memory, top row first.
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: a null buffer makes the context own its memory; sizes are bounded above.
        let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, Some(&space), info) }?;
        let stride = CGBitmapContextGetBytesPerRow(Some(&ctx));
        let data = CGBitmapContextGetData(Some(&ctx)).cast::<u8>();
        if data.is_null() || stride < w * 4 {
            return None;
        }
        // SAFETY: the context owns stride * h bytes and lives until the end of this function.
        let px = unsafe { std::slice::from_raw_parts_mut(data, stride * h) };
        let [r, g, b, _] = bg.0;
        for row in px.chunks_exact_mut(stride) {
            for p in row[..w * 4].as_chunks_mut::<4>().0 {
                *p = [b, g, r, 255];
            }
        }
        if let Some((text, variant, fg)) = glyph.filter(|(t, ..)| !t.trim().is_empty())
            && let Some(ra) = self.fonts.rasterize(text, variant)
        {
            // Where Renderer::text puts the glyph: left of the cell plus its bearing,
            // baseline minus its top.
            let x0 = ra.left;
            let y0 = self.fonts.baseline.round() as i32 - ra.top;
            for ry in 0..ra.height {
                let y = y0 + ry as i32;
                if y < 0 || y >= h as i32 {
                    continue;
                }
                for rx in 0..ra.width {
                    let x = x0 + rx as i32;
                    if x < 0 || x >= w as i32 {
                        continue;
                    }
                    let s = &ra.bgra[(ry * ra.width + rx) * 4..][..4];
                    let d = &mut px[y as usize * stride + x as usize * 4..][..4];
                    let a = s[3] as u32;
                    if a == 0 {
                        continue;
                    }
                    // A coloured glyph (emoji) keeps its colours; others take `fg` by coverage.
                    let src = if ra.colored {
                        [s[0] as u32, s[1] as u32, s[2] as u32]
                    } else {
                        [fg.0[2] as u32 * a / 255, fg.0[1] as u32 * a / 255, fg.0[0] as u32 * a / 255]
                    };
                    for i in 0..3 {
                        d[i] = (src[i] + d[i] as u32 * (255 - a) / 255).min(255) as u8;
                    }
                }
            }
        }
        CGBitmapContextCreateImage(Some(&ctx))
    }

    pub fn cell_size(&self) -> (f32, f32) {
        (self.fonts.cell_w, self.fonts.cell_h)
    }

    /// A line of text for a Core Animation layer of its own (FR-TAB-13): a `w` x `h` pixel
    /// pill of `bg` (round ends, clear and smoothed outside) with `chars` one a cell from
    /// `x0`, each in its colour, centred vertically. Made only when the text changes: the
    /// frames never draw it, and the compositor needs no mask for its shape.
    pub fn label_picture(
        &self,
        w: usize,
        h: usize,
        bg: Rgba,
        x0: usize,
        chars: &[(char, Rgba)],
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
        self.text_picture(w, h, bg, x0, chars, true)
    }

    /// The same line on a plain `w` x `h` rectangle (FR-WIN-6, the session line): a NUL
    /// char is an empty cell (the right half of a wide character before it).
    pub fn strip_picture(
        &self,
        w: usize,
        h: usize,
        bg: Rgba,
        x0: usize,
        chars: &[(char, Rgba)],
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
        self.text_picture(w, h, bg, x0, chars, false)
    }

    fn text_picture(
        &self,
        w: usize,
        h: usize,
        bg: Rgba,
        x0: usize,
        chars: &[(char, Rgba)],
        round: bool,
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
        use objc2_core_graphics::{
            CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData,
            CGColorSpace, CGImageAlphaInfo, CGImageByteOrderInfo,
        };
        if w == 0 || h == 0 || w > 4096 || h > 1024 {
            return None;
        }
        let space = CGColorSpace::new_device_rgb()?;
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        // SAFETY: a null buffer makes the context own its memory; sizes are bounded above.
        let ctx = unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, 0, Some(&space), info) }?;
        let stride = CGBitmapContextGetBytesPerRow(Some(&ctx));
        let data = CGBitmapContextGetData(Some(&ctx)).cast::<u8>();
        if data.is_null() || stride < w * 4 {
            return None;
        }
        // SAFETY: the context owns stride * h bytes and lives until the end of this function.
        let px = unsafe { std::slice::from_raw_parts_mut(data, stride * h) };
        let [r, g, b, _] = bg.0;
        for row in px.chunks_exact_mut(stride) {
            for p in row[..w * 4].as_chunks_mut::<4>().0 {
                *p = [b, g, r, 255];
            }
        }
        let cell_w = self.fonts.cell_w;
        let top = ((h as f32 - self.fonts.cell_h) / 2.0).round() as i32;
        for (i, (ch, fg)) in chars.iter().enumerate() {
            if *ch == '\0' {
                continue;
            }
            let mut buf = [0u8; 4];
            let Some(ra) = self.fonts.rasterize(ch.encode_utf8(&mut buf), 0) else { continue };
            let gx = x0 as i32 + (i as f32 * cell_w).round() as i32 + ra.left;
            let gy = top + self.fonts.baseline.round() as i32 - ra.top;
            for ry in 0..ra.height {
                let y = gy + ry as i32;
                if y < 0 || y >= h as i32 {
                    continue;
                }
                for rx in 0..ra.width {
                    let x = gx + rx as i32;
                    if x < 0 || x >= w as i32 {
                        continue;
                    }
                    let s = &ra.bgra[(ry * ra.width + rx) * 4..][..4];
                    let a = s[3] as u32;
                    if a == 0 {
                        continue;
                    }
                    let d = &mut px[y as usize * stride + x as usize * 4..][..4];
                    let src = if ra.colored {
                        [s[0] as u32, s[1] as u32, s[2] as u32]
                    } else {
                        [fg.0[2] as u32 * a / 255, fg.0[1] as u32 * a / 255, fg.0[0] as u32 * a / 255]
                    };
                    for k in 0..3 {
                        d[k] = (src[k] + d[k] as u32 * (255 - a) / 255).min(255) as u8;
                    }
                }
            }
        }
        if !round {
            return CGBitmapContextCreateImage(Some(&ctx));
        }
        // The round ends: each pixel keeps the share of it inside the pill (premultiplied).
        let r = h as f32 / 2.0;
        for y in 0..h {
            for x in 0..w {
                let (px_, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let cx = if px_ < r {
                    r
                } else if px_ > w as f32 - r {
                    w as f32 - r
                } else {
                    continue;
                };
                let d = ((px_ - cx).powi(2) + (py - r).powi(2)).sqrt();
                let cover = (r - d + 0.5).clamp(0.0, 1.0);
                if cover < 1.0 {
                    for c in &mut px[y * stride + x * 4..][..4] {
                        *c = (f32::from(*c) * cover).round() as u8;
                    }
                }
            }
        }
        CGBitmapContextCreateImage(Some(&ctx))
    }

    /// Bytes of GPU memory held by the atlases.
    pub fn atlas_bytes(&self) -> usize {
        self.mask.width() * self.mask.height() + self.color.width() * self.color.height() * 4
    }

    fn reset_atlas(&mut self, mask: usize, color: usize) {
        if let Some(t) = new_texture(&self.device, MTLPixelFormat::R8Unorm, mask) {
            self.mask = t;
            self.mask_shelf = Shelf::new(mask);
        }
        if let Some(t) = new_texture(&self.device, MTLPixelFormat::BGRA8Unorm, color) {
            self.color = t;
            self.color_shelf = Shelf::new(color);
        }
        self.chars.clear();
        self.clusters.clear();
        self.atlas_reset = true;
    }

    /// True once after the atlas was reset; see `atlas_reset`.
    pub fn take_atlas_reset(&mut self) -> bool {
        std::mem::take(&mut self.atlas_reset)
    }

    /// The window has drawn nothing for a while (NFR-MEM-5). The layer's drawables
    /// shrink to one pixel: the pool lets go of the spare ones (about 10 MB each for
    /// a 960x652 pt window on Retina) while the layer keeps showing the frame
    /// presented last; the next frame takes the size back. The glyph atlases and
    /// instance buffers become volatile, so they are not counted in the footprint
    /// and the system may take them back; the next frame rasterizes glyphs again
    /// then.
    pub fn rest(&mut self, layer: Option<&CAMetalLayer>) {
        if self.resting {
            return;
        }
        for cb in self.in_flight.iter_mut() {
            if let Some(cb) = cb.take() {
                cb.waitUntilCompleted();
            }
        }
        for (b, _) in self.buffers.iter().flatten() {
            b.setPurgeableState(MTLPurgeableState::Volatile);
        }
        self.mask.setPurgeableState(MTLPurgeableState::Volatile);
        self.color.setPurgeableState(MTLPurgeableState::Volatile);
        self.resting = true;
        if let Some(layer) = layer
            && self.shrunk.is_none()
        {
            self.shrunk = Some(layer.drawableSize());
            layer.setDrawableSize(PIXEL);
        }
    }

    /// Takes back what `rest` made volatile, before anything is drawn. Returns true
    /// when the system had emptied an atlas: glyphs queued before are gone.
    fn wake(&mut self) -> bool {
        if !std::mem::take(&mut self.resting) {
            return false;
        }
        for (b, _) in self.buffers.iter().flatten() {
            b.setPurgeableState(MTLPurgeableState::NonVolatile);
        }
        let mask = self.mask.setPurgeableState(MTLPurgeableState::NonVolatile);
        let color = self.color.setPurgeableState(MTLPurgeableState::NonVolatile);
        if mask == MTLPurgeableState::Empty || color == MTLPurgeableState::Empty {
            // The system took the pixels: every glyph is rasterized again into the
            // same textures. Nothing of this frame is queued yet, so no redraw is needed.
            let (m, c) = (self.mask.width(), self.color.width());
            self.mask_shelf = Shelf::new(m);
            self.color_shelf = Shelf::new(c);
            self.chars.clear();
            self.clusters.clear();
            self.stale = true;
            return true;
        }
        false
    }

    /// Starts a frame of `width` x `height` pixels.
    pub fn begin(&mut self, width: f32, height: f32, clear: Rgba) {
        self.wake();
        self.stale = false;
        self.width = width.max(1.0);
        self.height = height.max(1.0);
        self.clear = clear;
        self.backgrounds.clear();
        self.glyphs.clear();
        self.lines.clear();
        self.overlays.clear();
        // Between frames only: in the middle of one the places given before would be of an atlas
        // that is gone. A screen with more distinct clusters than that keeps all of them.
        let shown = std::mem::take(&mut self.clusters_drawn);
        if self.clusters.len() >= MAX_CLUSTERS.max(shown * 2) {
            let (m, c) = (self.mask.width(), self.color.width());
            self.reset_atlas(m, c);
            self.atlas_reset = false;
        }
    }

    /// Pixel position of cell (0, 0).
    pub fn set_origin(&mut self, x: f32, y: f32) {
        self.origin = (x, y);
    }

    fn cell_xy(&self, col: f32, row: f32) -> (f32, f32) {
        (self.origin.0 + col * self.fonts.cell_w, self.origin.1 + row * self.fonts.cell_h)
    }

    /// A filled rectangle in pixels, drawn under text.
    pub fn fill_px(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        if c.0[3] == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        self.backgrounds.push(Instance { rect: [x, y, w, h], uv: [0; 4], color: c.0, mode: 0 });
    }

    /// A filled rectangle in pixels, drawn over text (cursor, selection marks).
    pub fn overlay_px(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
        if c.0[3] == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        self.overlays.push(Instance { rect: [x, y, w, h], uv: [0; 4], color: c.0, mode: 0 });
    }

    /// Background of `n` cells.
    pub fn fill_cells(&mut self, col: usize, row: usize, n: usize, c: Rgba) {
        let (x, y) = self.cell_xy(col as f32, row as f32);
        self.fill_px(x, y, n as f32 * self.fonts.cell_w, self.fonts.cell_h, c);
    }

    /// Underline or strike-through line over `n` cells.
    pub fn line_cells(&mut self, col: usize, row: usize, n: usize, strike: bool, c: Rgba) {
        let (x, y) = self.cell_xy(col as f32, row as f32);
        let t = self.fonts.underline_thickness;
        let off = if strike { (self.fonts.baseline * 0.65).round() } else { self.fonts.underline_pos };
        self.overlays.push(Instance {
            rect: [x, y + off, n as f32 * self.fonts.cell_w, t],
            uv: [0; 4],
            color: c.0,
            mode: 0,
        });
    }

    /// Underline of a shape over `n` cells (FR-VT-3): one instance whatever the shape, its
    /// shader draws it from the place of the pixel. Its period is a cell (or a whole
    /// part of one), so a wave goes on from cell to cell without a seam.
    pub fn underline_cells(&mut self, col: usize, row: usize, n: usize, shape: Underline, c: Rgba) {
        if shape == Underline::Single {
            return self.line_cells(col, row, n, false, c);
        }
        let (x, y) = self.cell_xy(col as f32, row as f32);
        let (cell_w, cell_h) = (self.fonts.cell_w, self.fonts.cell_h);
        // At least a point thick, as box lines: finer dots and waves are lost on Retina.
        let t = self.fonts.underline_thickness.max(self.scale.round());
        let h = if matches!(shape, Underline::Double | Underline::Curly) { 3.0 * t } else { t };
        // Where the straight line is, or higher when the cell has no room for it there: the
        // next row stays clean.
        let top = self.fonts.underline_pos.min(cell_h - h).max(0.0);
        let period = match shape {
            // Dots with gaps of their own size or wider, a whole number of them in a cell; the
            // shader starts each on a whole pixel.
            Underline::Dotted => cell_w / (cell_w / (2.0 * t)).floor().max(1.0),
            _ => cell_w,
        };
        let kind = match shape {
            Underline::Single | Underline::Double => 0,
            Underline::Curly => 1,
            Underline::Dotted => 2,
            Underline::Dashed => 3,
        };
        let w = n as f32 * cell_w;
        // As shader.metal takes it apart: the shape, the thickness, the period in 1/64 px.
        let mode = kind | (t.min(255.0) as u32) << 8 | ((period * 64.0).round().min(65535.0) as u32) << 16;
        self.lines.push(Instance { rect: [x, y + top, w, h], uv: [0, 0, w as u16, h as u16], color: c.0, mode });
    }

    /// Text of one cell (a character or a cluster) in a font variant.
    pub fn text(&mut self, col: usize, row: usize, text: &str, variant: u8, fg: Rgba) {
        let mut chars = text.chars();
        if let (Some(c), None) = (text.chars().next(), text.chars().nth(1))
            && ('─'..='▟').contains(&c)
        {
            let (w, h) = (self.fonts.cell_w, self.fonts.cell_h);
            let light = self.fonts.underline_thickness.max((self.scale).round());
            if let Some(rects) = boxes::shapes(c, w, h, light) {
                let (x, y) = self.cell_xy(col as f32, row as f32);
                for &[rx, ry, rw, rh, a] in rects.iter() {
                    let alpha = (fg.0[3] as f32 * a / 255.0) as u8;
                    self.glyphs.push(Instance {
                        rect: [x + rx, y + ry, rw, rh],
                        uv: [0; 4],
                        color: [fg.0[0], fg.0[1], fg.0[2], alpha],
                        mode: 0,
                    });
                }
                return;
            }
        }
        let glyph = match (chars.next(), chars.next()) {
            (None, _) => return,
            (Some(' '), None) => return,
            (Some(c), None) => self.char_glyph(c, variant),
            _ => self.cluster_glyph(text, variant),
        };
        let Some(g) = glyph else { return };
        let (x, y) = self.cell_xy(col as f32, row as f32);
        let gx = x + g.left as f32;
        let gy = y + self.fonts.baseline - g.top as f32;
        self.glyphs.push(Instance {
            rect: [gx, gy, g.w as f32, g.h as f32],
            uv: [g.x, g.y, g.w, g.h],
            color: fg.0,
            mode: if g.colored { 2 } else { 1 },
        });
    }

    fn char_glyph(&mut self, c: char, variant: u8) -> Option<Glyph> {
        if let Some(g) = self.chars.get(&(c, variant)) {
            return *g;
        }
        let mut buf = [0u8; 4];
        let g = self.rasterize(c.encode_utf8(&mut buf), variant);
        self.chars.insert((c, variant), g);
        g
    }

    fn cluster_glyph(&mut self, s: &str, variant: u8) -> Option<Glyph> {
        // Clusters come from program output: bounded in length (as in ferma-core)
        // and, from frame to frame, in number (`begin`), so a stream of unique clusters cannot
        // grow the cache.
        if s.len() > MAX_CLUSTER_BYTES {
            return None;
        }
        self.clusters_drawn += 1;
        let v = (variant & 3) as usize;
        if let Some(slot) = self.clusters.get(s).and_then(|e| e[v]) {
            return slot;
        }
        let g = self.rasterize(s, variant);
        self.clusters.entry(s.into()).or_default()[v] = Some(g);
        g
    }

    fn rasterize(&mut self, s: &str, variant: u8) -> Option<Glyph> {
        let r = self.fonts.rasterize(s, variant)?;
        for attempt in 0..2 {
            let shelf = if r.colored { &mut self.color_shelf } else { &mut self.mask_shelf };
            if let Some((x, y)) = shelf.place(r.width, r.height) {
                self.upload(&r, x, y);
                return Some(Glyph {
                    x: x as u16,
                    y: y as u16,
                    w: r.width as u16,
                    h: r.height as u16,
                    left: r.left as i16,
                    top: r.top as i16,
                    colored: r.colored,
                });
            }
            if attempt == 0 {
                // Full: grow only the atlas that overflowed (up to the limit) and start
                // the cache over; the caller redraws the frame (take_atlas_reset).
                let (m, c) = (self.mask.width(), self.color.width());
                if r.colored {
                    self.reset_atlas(m, (c * 2).min(ATLAS_MAX));
                } else {
                    self.reset_atlas((m * 2).min(ATLAS_MAX), c);
                }
            }
        }
        None
    }

    fn upload(&mut self, r: &font::Raster, x: usize, y: usize) {
        if r.colored {
            // SAFETY: the region lies inside the texture (placed by the shelf) and the
            // buffer holds width * height BGRA pixels.
            unsafe {
                self.color.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region(x, y, r.width, r.height),
                    0,
                    NonNull::new_unchecked(r.bgra.as_ptr() as *mut _),
                    r.width * 4,
                );
            }
        } else {
            let alpha: Vec<u8> = r.bgra.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
            // SAFETY: as above, one byte per pixel.
            unsafe {
                self.mask.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region(x, y, r.width, r.height),
                    0,
                    NonNull::new_unchecked(alpha.as_ptr() as *mut _),
                    r.width,
                );
            }
        }
    }

    /// Writes the frame's instances into a reused shared buffer.
    fn fill_buffer(&mut self) -> Option<(Retained<Buffer>, usize)> {
        let i = self.next;
        self.next ^= 1;
        if let Some(cb) = self.in_flight[i].take() {
            // The GPU may still read this buffer from two frames ago.
            cb.waitUntilCompleted();
        }
        let count = self.backgrounds.len() + self.glyphs.len() + self.lines.len() + self.overlays.len();
        let bytes = (count.max(1) * 32).next_power_of_two();
        let fits = self.buffers[i].as_ref().is_some_and(|(_, cap)| *cap >= bytes && *cap <= bytes * 4);
        if !fits {
            let b = self.device.newBufferWithLength_options(bytes, MTLResourceOptions::StorageModeShared)?;
            self.buffers[i] = Some((b, bytes));
        }
        let (buf, _) = self.buffers[i].clone()?;
        let dst = buf.contents().as_ptr().cast::<Instance>();
        let mut at = 0;
        for list in [&self.backgrounds, &self.glyphs, &self.lines, &self.overlays] {
            // SAFETY: the buffer has room for `count` instances and is not used by the GPU (waited above).
            unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), dst.add(at), list.len()) };
            at += list.len();
        }
        Some((buf, count))
    }

    fn encode(&mut self, target: &Texture, cb: &CommandBuffer) -> Option<()> {
        if !self.lines.is_empty() && self.line_pipeline.is_none() {
            self.line_pipeline = Some(new_pipeline(&self.device, &self.library, "fs_line").ok());
        }
        let (buf, count) = self.fill_buffer()?;
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        // SAFETY: index 0 always exists.
        let ca = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        ca.setTexture(Some(target));
        ca.setLoadAction(MTLLoadAction::Clear);
        ca.setStoreAction(MTLStoreAction::Store);
        let [r, g, b, a] = self.clear.0;
        ca.setClearColor(MTLClearColor {
            red: r as f64 / 255.0,
            green: g as f64 / 255.0,
            blue: b as f64 / 255.0,
            alpha: a as f64 / 255.0,
        });
        let enc = cb.renderCommandEncoderWithDescriptor(&pass)?;
        enc.setRenderPipelineState(&self.pipeline);
        let viewport = [self.width, self.height];
        // SAFETY: buffer 0 holds `count` instances; buffer 1 is 8 bytes of constants
        // copied by Metal; textures stay alive until the command buffer completes.
        unsafe {
            enc.setVertexBuffer_offset_atIndex(Some(&buf), 0, 0);
            enc.setVertexBytes_length_atIndex(NonNull::new_unchecked(viewport.as_ptr() as *mut _), 8, 1);
            enc.setFragmentTexture_atIndex(Some(&self.mask), 0);
            enc.setFragmentTexture_atIndex(Some(&self.color), 1);
            // One draw, but for a frame with underlines of a shape: what is under them, they,
            // and what is over them.
            let before = self.backgrounds.len() + self.glyphs.len();
            let lines = self.lines.len();
            let runs = match lines {
                0 => [(&self.pipeline, 0, count), (&self.pipeline, 0, 0), (&self.pipeline, 0, 0)],
                _ => [
                    (&self.pipeline, 0, before),
                    (self.line_pipeline.as_ref()?.as_ref().unwrap_or(&self.pipeline), before, lines),
                    (&self.pipeline, before + lines, count - before - lines),
                ],
            };
            for (i, (pipeline, from, n)) in runs.into_iter().enumerate().filter(|(_, r)| r.2 > 0) {
                if i > 0 {
                    enc.setRenderPipelineState(pipeline);
                    enc.setVertexBufferOffset_atIndex(from * std::mem::size_of::<Instance>(), 0);
                }
                enc.drawPrimitives_vertexStart_vertexCount_instanceCount(MTLPrimitiveType::TriangleStrip, 0, 4, n);
            }
        }
        enc.endEncoding();
        Some(())
    }

    /// Draws the frame into the layer's next drawable and presents it.
    pub fn present(&mut self, layer: &CAMetalLayer) -> bool {
        if let Some(size) = self.shrunk.take()
            && layer.drawableSize() == PIXEL
        {
            // Unless the window took a size of its own meanwhile.
            layer.setDrawableSize(size);
        }
        let Some(drawable) = layer.nextDrawable() else { return false };
        let Some(cb) = self.queue.commandBuffer() else { return false };
        let texture = drawable.texture();
        if self.encode(&texture, &cb).is_none() {
            return false;
        }
        let d: &ProtocolObject<dyn objc2_metal::MTLDrawable> = ProtocolObject::from_ref(&*drawable);
        cb.presentDrawable(d);
        cb.commit();
        self.in_flight[self.next ^ 1] = Some(cb);
        true
    }

    /// Waits until the last frame is on its way to the screen: what is shown right after shows it,
    /// not the one before.
    pub fn wait_scheduled(&self) {
        if let Some(cb) = &self.in_flight[self.next ^ 1] {
            cb.waitUntilScheduled();
        }
    }

    /// Draws the frame into memory: RGBA rows, top first (for tests and snapshots).
    pub fn render_to_rgba(&mut self) -> Option<Vec<u8>> {
        // The frame drawn last, again (a debug snapshot after a rest): gone when the
        // system emptied the atlases meanwhile, until the next frame. A snapshot is
        // no frame: the renderer goes back to rest after it.
        let resting = self.resting;
        self.wake();
        if self.stale {
            if resting {
                self.rest(None);
            }
            return None;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        // SAFETY: plain render target descriptor.
        let tex = unsafe {
            let d = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                w,
                h,
                false,
            );
            d.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            d.setStorageMode(MTLStorageMode::Shared);
            self.device.newTextureWithDescriptor(&d)?
        };
        let cb = self.queue.commandBuffer()?;
        self.encode(&tex, &cb)?;
        cb.commit();
        cb.waitUntilCompleted();
        let mut bgra = vec![0u8; w * h * 4];
        // SAFETY: the buffer holds w * h pixels of 4 bytes; the GPU work is complete.
        unsafe {
            tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new_unchecked(bgra.as_mut_ptr().cast()),
                w * 4,
                region(0, 0, w, h),
                0,
            );
        }
        for p in bgra.as_chunks_mut::<4>().0.iter_mut() {
            p.swap(0, 2);
        }
        if resting {
            self.rest(None);
        }
        Some(bgra)
    }

    /// Configures a layer for this renderer (section 6.3: two drawables, framebuffer only).
    pub fn configure_layer(&self, layer: &CAMetalLayer) {
        layer.setDevice(Some(&self.device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setMaximumDrawableCount(2);
        layer.setOpaque(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: Rgba = Rgba([10, 20, 30, 255]);
    const WHITE: Rgba = Rgba([255, 255, 255, 255]);

    fn draw(r: &mut Renderer) -> Vec<u8> {
        let (cw, ch) = r.cell_size();
        r.begin((cw * 8.0).round(), ch.round(), CLEAR);
        for (i, t) in ["A", "g", "€", "\u{1F600}", "e\u{301}"].iter().enumerate() {
            r.text(i, 0, t, 0, WHITE);
        }
        r.render_to_rgba().expect("a frame in memory")
    }

    fn state(t: &Texture) -> MTLPurgeableState {
        t.setPurgeableState(MTLPurgeableState::KeepCurrent)
    }

    fn wipe(r: &Renderer) {
        for (t, bytes) in [(&r.mask, 1), (&r.color, 4)] {
            let (w, h) = (t.width(), t.height());
            let zeros = vec![0u8; w * h * bytes];
            // SAFETY: the region is the whole texture and the buffer holds all its pixels.
            unsafe {
                t.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region(0, 0, w, h),
                    0,
                    NonNull::new_unchecked(zeros.as_ptr() as *mut _),
                    w * bytes,
                );
            }
        }
    }

    #[test]
    fn a_frame_after_a_rest_is_the_same_frame() {
        // NFR-MEM-5: at rest the atlases are volatile; the next frame takes them back
        // as they were, and a later rest makes them volatile again.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        let before = draw(&mut r);
        for round in 0..2 {
            r.rest(None);
            // Volatile, or taken by the system already.
            for t in [&r.mask, &r.color] {
                assert_ne!(state(t), MTLPurgeableState::NonVolatile);
            }
            let after = draw(&mut r);
            assert!(before == after, "the frame after rest {round} differs");
            assert_eq!(
                (state(&r.mask), state(&r.color)),
                (MTLPurgeableState::NonVolatile, MTLPurgeableState::NonVolatile),
                "a frame takes the atlases back"
            );
            for (b, _) in r.buffers.iter().flatten() {
                assert_eq!(b.setPurgeableState(MTLPurgeableState::KeepCurrent), MTLPurgeableState::NonVolatile);
            }
        }
    }

    #[test]
    fn a_rest_keeps_the_glyphs_where_they_are() {
        // The atlases the system left alone are used as they are: no glyph is
        // rasterized again after a rest. Wiped behind the renderer's back, the glyphs
        // are gone from the frame, which shows they come from the atlas.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        let before = draw(&mut r);
        r.rest(None);
        wipe(&r);
        if r.wake() {
            // The system took them: memory is short on this Mac, and the glyphs are to be
            // rasterized again.
            return;
        }
        let after = draw(&mut r);
        assert!(before != after, "the glyphs were rasterized again after a rest");
    }

    fn layer(r: &Renderer, w: f64, h: f64) -> objc2::rc::Retained<CAMetalLayer> {
        let layer = CAMetalLayer::new();
        r.configure_layer(&layer);
        layer.setDrawableSize(objc2_core_foundation::CGSize { width: w, height: h });
        layer
    }

    #[test]
    fn a_resting_layer_lets_its_drawables_go_and_the_next_frame_takes_the_size_back() {
        // NFR-MEM-5: at rest the drawables shrink to a pixel, so the pool frees the
        // spare ones; the next frame is drawn at the size the window had.
        let mut r = Renderer::new("Menlo", 13.0, 2.0).expect("a Metal device and the Menlo font");
        let layer = layer(&r, 640.0, 480.0);
        draw(&mut r);
        assert!(r.present(&layer), "a frame before the rest");
        for round in 0..2 {
            r.rest(Some(&layer));
            assert_eq!(layer.drawableSize(), PIXEL, "rest {round}");
            draw(&mut r);
            assert!(r.present(&layer), "a frame after rest {round}");
            assert_eq!((layer.drawableSize().width, layer.drawableSize().height), (640.0, 480.0));
        }
    }

    #[test]
    fn no_snapshot_from_atlases_the_system_emptied_until_the_next_frame() {
        // A snapshot after the system took the atlases would show the frame without
        // its text: there is none until a frame queues the glyphs again.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        let before = draw(&mut r);
        r.rest(None);
        r.mask.setPurgeableState(MTLPurgeableState::Empty);
        r.color.setPurgeableState(MTLPurgeableState::Empty);
        assert!(r.render_to_rgba().is_none(), "the first snapshot after the atlases went");
        wipe(&r);
        assert!(r.render_to_rgba().is_none(), "the second snapshot, still before a frame");
        assert!(r.resting, "snapshots leave the renderer at rest");
        let after = draw(&mut r);
        assert!(before == after, "the next frame has its glyphs again");
    }

    #[test]
    fn a_snapshot_at_rest_leaves_the_renderer_at_rest() {
        // A debug snapshot draws the last frame into memory; it is no frame, so the
        // atlases go back to volatile after it.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        let before = draw(&mut r);
        r.rest(None);
        // None when the system took the glyphs: memory is short on this Mac.
        let snapshot = r.render_to_rgba();
        assert!(snapshot.is_some() || r.stale, "a snapshot");
        assert!(snapshot.is_none_or(|s| s == before), "the snapshot shows the last frame");
        assert!(r.resting);
        for t in [&r.mask, &r.color] {
            assert_ne!(state(t), MTLPurgeableState::NonVolatile);
        }
    }

    #[test]
    fn a_size_the_window_set_during_a_rest_is_kept() {
        // A resize while resting sets the layer's size itself; the next frame must
        // not put back the size from before the rest.
        let mut r = Renderer::new("Menlo", 13.0, 2.0).expect("a Metal device and the Menlo font");
        let layer = layer(&r, 640.0, 480.0);
        draw(&mut r);
        assert!(r.present(&layer));
        r.rest(Some(&layer));
        layer.setDrawableSize(objc2_core_foundation::CGSize { width: 800.0, height: 600.0 });
        draw(&mut r);
        assert!(r.present(&layer));
        assert_eq!((layer.drawableSize().width, layer.drawableSize().height), (800.0, 600.0));
        // And the rest after that shrinks from the new size and gives it back.
        r.rest(Some(&layer));
        draw(&mut r);
        assert!(r.present(&layer));
        assert_eq!((layer.drawableSize().width, layer.drawableSize().height), (800.0, 600.0));
    }

    #[test]
    fn atlases_the_system_emptied_at_rest_are_filled_again() {
        // NFR-MEM-5: the system may discard volatile atlases; the next frame then
        // rasterizes its glyphs again instead of drawing them from empty textures.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        let before = draw(&mut r);
        r.rest(None);
        r.mask.setPurgeableState(MTLPurgeableState::Empty);
        r.color.setPurgeableState(MTLPurgeableState::Empty);
        r.wake();
        assert!(r.chars.is_empty() && r.clusters.is_empty(), "no glyph is taken from an emptied atlas");
        // What the system took is gone: on this Mac Empty may leave the pixels in
        // place, so they are wiped here.
        wipe(&r);
        let after = draw(&mut r);
        assert!(before == after, "glyphs are missing after the atlases were emptied");
    }

    #[test]
    fn underlines_of_a_shape_are_drawn_apart_and_only_when_there_are_any() {
        // FR-VT-3, NFR-PERF-7: their shader costs a frame without them nothing; what is under
        // and over them stays so.
        let mut r = Renderer::new("Menlo", 13.0, 1.0).expect("a Metal device and the Menlo font");
        draw(&mut r);
        assert!(r.line_pipeline.is_none(), "no pipeline for a frame without them");
        let (cw, ch) = r.cell_size();
        let w = cw as usize * 3;
        let red = Rgba([200, 30, 40, 255]);
        r.begin(w as f32, ch, CLEAR);
        r.fill_cells(0, 0, 3, red);
        r.text(0, 0, "M", 0, WHITE);
        for x in 0..3 {
            r.underline_cells(x, 0, 1, Underline::Double, WHITE);
        }
        r.overlay_px(cw * 2.0, 0.0, cw, ch, CLEAR);
        let px = r.render_to_rgba().expect("a frame in memory");
        assert!(matches!(r.line_pipeline, Some(Some(_))));
        // The colours of a column of pixels, top to bottom.
        let column =
            |x: usize| (0..ch as usize).map(move |y| (y * w + x) * 4).map(|i| [px[i], px[i + 1], px[i + 2], px[i + 3]]);
        let cell = cw as usize;
        assert!((0..cell).any(|x| column(x).take(ch as usize / 2).any(|p| p == WHITE.0)), "the text");
        assert_eq!(column(cell + 1).filter(|p| *p == WHITE.0).count(), 2, "two lines over the background");
        assert_eq!(column(cell + 1).filter(|p| *p == red.0).count(), ch as usize - 2, "which shows around them");
        assert!(column(2 * cell + 1).all(|p| p == CLEAR.0), "an overlay (the cursor) covers them");
    }

    /// Milliseconds the GPU took for the frame queued: the median of `n` runs.
    fn gpu_ms(r: &mut Renderer, n: usize) -> f64 {
        let (w, h) = (r.width as usize, r.height as usize);
        // SAFETY: a plain render target descriptor.
        let tex = unsafe {
            let d = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                w,
                h,
                false,
            );
            d.setUsage(MTLTextureUsage::RenderTarget);
            d.setStorageMode(MTLStorageMode::Private);
            r.device.newTextureWithDescriptor(&d).expect("a texture")
        };
        let mut ms: Vec<f64> = (0..n)
            .map(|_| {
                let cb = r.queue.commandBuffer().expect("a command buffer");
                r.encode(&tex, &cb).expect("a frame");
                cb.commit();
                cb.waitUntilCompleted();
                (cb.GPUEndTime() - cb.GPUStartTime()) * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        ms[n / 2]
    }

    #[test]
    #[ignore = "a measure: cargo test --release -p ferma-render underlines_on_the_gpu -- --ignored --nocapture"]
    fn underlines_on_the_gpu() {
        // FR-VT-3: a 5K screen full of underlined text, by shape; in turns, as the clock of
        // the GPU follows the load.
        let mut r = Renderer::new("Menlo", 13.0, 2.0).expect("a Metal device and the Menlo font");
        let (cw, ch) = r.cell_size();
        let (cols, rows) = ((5120.0 / cw) as usize, (2880.0 / ch) as usize);
        let shapes = [None, Some(Underline::Single), Some(Underline::Curly), Some(Underline::Dotted)];
        for round in 0..4 {
            for shape in shapes {
                r.begin(5120.0, 2880.0, CLEAR);
                for (y, x) in (0..rows).flat_map(|y| (0..cols).map(move |x| (y, x))) {
                    r.text(x, y, "a", 0, WHITE);
                    if let Some(s) = shape {
                        r.underline_cells(x, y, 1, s, WHITE);
                    }
                }
                let ms = gpu_ms(&mut r, 200);
                println!(
                    "round {round} {shape:?}: {ms:.3} ms, {} instances",
                    r.glyphs.len() + r.lines.len() + r.overlays.len()
                );
            }
        }
    }
}
