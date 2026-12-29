//! Modelo ligero de edición no destructiva y guardado atómico sin dependencias extra.

use std::{
    borrow::Cow,
    fs::{self, File, OpenOptions},
    io::BufWriter,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use image::{
    DynamicImage, ExtendedColorType, ImageEncoder, RgbImage, Rgba, RgbaImage,
    codecs::{bmp::BmpEncoder, jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder},
    imageops::{self, FilterType},
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

const DARK_BG_RGB: [u8; 3] = [15, 17, 21];
const DARK_BG_RGBA: [u8; 4] = [15, 17, 21, 255];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    #[cfg(test)]
    pub fn from_points(x0: i32, y0: i32, x1: i32, y1: i32, bounds_w: u32, bounds_h: u32) -> Self {
        let max_w = bounds_w.max(1);
        let max_h = bounds_h.max(1);
        let min_x = x0.min(x1).clamp(0, (max_w - 1) as i32) as u32;
        let min_y = y0.min(y1).clamp(0, (max_h - 1) as i32) as u32;
        let max_x = x0.max(x1).clamp(0, max_w as i32) as u32;
        let max_y = y0.max(y1).clamp(0, max_h as i32) as u32;
        let width = max_x.saturating_sub(min_x).max(1).min(max_w - min_x);
        let height = max_y.saturating_sub(min_y).max(1).min(max_h - min_y);
        Self {
            x: min_x,
            y: min_y,
            width,
            height,
        }
    }

    pub fn clamped(self, bounds_w: u32, bounds_h: u32) -> Self {
        if bounds_w == 0 || bounds_h == 0 {
            return Self {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            };
        }
        let x = self.x.min(bounds_w - 1);
        let y = self.y.min(bounds_h - 1);
        let width = self.width.max(1).min(bounds_w - x);
        let height = self.height.max(1).min(bounds_h - y);
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectRatio {
    Free,
    Original,
    Square,
    R16_9,
    R9_16,
    R4_3,
    R3_4,
    R3_2,
    R2_3,
    R4_5,
    R2_1,
    R16_10,
}

impl AspectRatio {
    pub const PRIMARY: &[Self] = &[
        Self::Free,
        Self::Original,
        Self::Square,
        Self::R16_9,
        Self::R9_16,
        Self::R4_3,
        Self::R3_4,
        Self::R3_2,
        Self::R2_3,
    ];

    pub const MORE: &[Self] = &[Self::R4_5, Self::R2_1, Self::R16_10];

    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "Libre",
            Self::Original => "Original",
            Self::Square => "1:1",
            Self::R16_9 => "16:9",
            Self::R9_16 => "9:16",
            Self::R4_3 => "4:3",
            Self::R3_4 => "3:4",
            Self::R3_2 => "3:2",
            Self::R2_3 => "2:3",
            Self::R4_5 => "4:5",
            Self::R2_1 => "2:1",
            Self::R16_10 => "16:10",
        }
    }

    pub fn ratio(self, original_size: (u32, u32)) -> Option<f32> {
        Some(match self {
            Self::Free => return None,
            Self::Original => {
                let (w, h) = original_size;
                if h == 0 {
                    return None;
                }
                w as f32 / h as f32
            }
            Self::Square => 1.0,
            Self::R16_9 => 16.0 / 9.0,
            Self::R9_16 => 9.0 / 16.0,
            Self::R4_3 => 4.0 / 3.0,
            Self::R3_4 => 3.0 / 4.0,
            Self::R3_2 => 3.0 / 2.0,
            Self::R2_3 => 2.0 / 3.0,
            Self::R4_5 => 4.0 / 5.0,
            Self::R2_1 => 2.0,
            Self::R16_10 => 16.0 / 10.0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditOp {
    Crop(CropRect),
    Rotate90 {
        clockwise: bool,
    },
    FlipH,
    FlipV,
    Straighten {
        degrees: f32,
        dark_background: bool,
    },
    Rect {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: [u8; 4],
        thickness: u32,
    },
    Arrow {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: [u8; 4],
        thickness: u32,
    },
    Pixelate {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        block_size: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditTool {
    Crop,
    Transform,
    Rect,
    Arrow,
    Pixelate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeSize {
    Thin,
    Medium,
    Thick,
}

impl StrokeSize {
    pub const ALL: &[Self] = &[Self::Thin, Self::Medium, Self::Thick];

    pub fn label(self) -> &'static str {
        match self {
            Self::Thin => "Fino",
            Self::Medium => "Medio",
            Self::Thick => "Grueso",
        }
    }

    pub fn stroke_px(self, image_size: (u32, u32)) -> u32 {
        let base = match self {
            Self::Thin => 3.0,
            Self::Medium => 6.0,
            Self::Thick => 11.0,
        };
        let scale = (image_size.0.max(image_size.1) as f32 / 1200.0).clamp(1.0, 3.0);
        (base * scale).round() as u32
    }

    pub fn pixelate_block(self, image_size: (u32, u32)) -> u32 {
        let base = match self {
            Self::Thin => 10.0,
            Self::Medium => 18.0,
            Self::Thick => 30.0,
        };
        let scale = (image_size.0.max(image_size.1) as f32 / 1200.0).clamp(1.0, 3.0);
        (base * scale).round() as u32
    }
}

pub const QUICK_COLORS: &[(&str, [u8; 4])] = &[
    ("Rojo", [239, 68, 68, 255]),
    ("Verde agua", [110, 218, 206, 255]),
    ("Amarillo", [250, 204, 21, 255]),
    ("Blanco", [248, 250, 252, 255]),
    ("Negro", [17, 24, 39, 255]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFormat {
    Png,
    Jpeg,
    WebP,
    Bmp,
}

impl SaveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("png") {
            Some(Self::Png)
        } else if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
            Some(Self::Jpeg)
        } else if ext.eq_ignore_ascii_case("webp") {
            Some(Self::WebP)
        } else if ext.eq_ignore_ascii_case("bmp") {
            Some(Self::Bmp)
        } else {
            None
        }
    }

    pub fn default_dark_straighten_bg(path: &Path) -> bool {
        matches!(Self::from_path(path), Some(Self::Jpeg | Self::Bmp))
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
        }
    }
}

pub struct EditorSession {
    preview_base: RgbaImage,
    logical_base_size: (u32, u32),
    preview_scale: f32,
    ops: Vec<EditOp>,
    redo_stack: Vec<EditOp>,
    pub tool: EditTool,
    pub aspect: AspectRatio,
    pub color_index: usize,
    pub stroke_size: StrokeSize,
    pub straighten_dark_bg: bool,
    pub live_straighten: Option<f32>,
}

impl EditorSession {
    pub fn new(full_image: &DynamicImage, source_path: &Path, max_preview_side: u32) -> Self {
        let logical_base_size = (full_image.width().max(1), full_image.height().max(1));
        let limit = max_preview_side.clamp(1, 2048);
        let max_dim = logical_base_size.0.max(logical_base_size.1);
        let (preview_base, preview_scale) = if max_dim > limit {
            let scale = limit as f32 / max_dim as f32;
            let pw = ((logical_base_size.0 as f32 * scale).round() as u32).max(1);
            let ph = ((logical_base_size.1 as f32 * scale).round() as u32).max(1);
            let resized = imageops::resize(
                image_to_rgba(full_image).as_ref(),
                pw,
                ph,
                FilterType::Triangle,
            );
            let actual_scale = pw as f32 / logical_base_size.0 as f32;
            (resized, actual_scale)
        } else {
            (image_to_rgba(full_image).into_owned(), 1.0)
        };

        Self {
            preview_base,
            logical_base_size,
            preview_scale,
            ops: Vec::new(),
            redo_stack: Vec::new(),
            tool: EditTool::Crop,
            aspect: AspectRatio::Free,
            color_index: 0,
            stroke_size: StrokeSize::Medium,
            straighten_dark_bg: SaveFormat::default_dark_straighten_bg(source_path),
            live_straighten: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.ops.is_empty() || self.live_straighten.is_some_and(|deg| deg.abs() >= 0.05)
    }

    pub fn can_undo(&self) -> bool {
        !self.ops.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn ops(&self) -> &[EditOp] {
        &self.ops
    }

    pub fn current_color(&self) -> [u8; 4] {
        QUICK_COLORS
            .get(self.color_index)
            .map_or(QUICK_COLORS[0].1, |(_, c)| *c)
    }

    pub fn logical_dimensions(&self) -> (u32, u32) {
        let preview_ops = self.effective_ops();
        output_dimensions(self.logical_base_size, &preview_ops)
    }

    pub fn current_straighten_degrees(&self) -> f32 {
        if let Some(live) = self.live_straighten {
            return live;
        }
        match self.ops.last() {
            Some(EditOp::Straighten { degrees, .. }) => *degrees,
            _ => 0.0,
        }
    }

    pub fn push(&mut self, op: EditOp) {
        self.live_straighten = None;
        self.ops.push(op);
        self.redo_stack.clear();
    }

    pub fn set_straighten_live(&mut self, degrees: f32) {
        self.live_straighten = Some(degrees.clamp(-45.0, 45.0));
    }

    pub fn commit_straighten(&mut self, degrees: f32) {
        let clamped = degrees.clamp(-45.0, 45.0);
        self.live_straighten = None;
        let trailing_straighten = matches!(self.ops.last(), Some(EditOp::Straighten { .. }));
        if clamped.abs() < 0.05 {
            if trailing_straighten {
                self.ops.pop();
                self.redo_stack.clear();
            }
            return;
        }
        let op = EditOp::Straighten {
            degrees: clamped,
            dark_background: self.straighten_dark_bg,
        };
        if trailing_straighten {
            if let Some(last) = self.ops.last_mut() {
                *last = op;
            }
        } else {
            self.ops.push(op);
        }
        self.redo_stack.clear();
    }

    pub fn set_straighten_dark_bg(&mut self, dark_background: bool) {
        self.straighten_dark_bg = dark_background;
        if let Some(EditOp::Straighten {
            dark_background: bg,
            ..
        }) = self.ops.last_mut()
        {
            *bg = dark_background;
        }
    }

    pub fn undo(&mut self) -> bool {
        self.live_straighten = None;
        if let Some(op) = self.ops.pop() {
            self.redo_stack.push(op);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.live_straighten = None;
        if let Some(op) = self.redo_stack.pop() {
            self.ops.push(op);
            true
        } else {
            false
        }
    }

    pub fn revert(&mut self) -> bool {
        let had_changes = self.is_dirty();
        self.live_straighten = None;
        self.ops.clear();
        self.redo_stack.clear();
        had_changes
    }

    pub fn mark_saved(&mut self, full_image: &DynamicImage, max_preview_side: u32) {
        let saved_size = (full_image.width().max(1), full_image.height().max(1));
        let limit = max_preview_side.clamp(1, 2048);
        let max_dim = saved_size.0.max(saved_size.1);
        let (preview_base, preview_scale) = if max_dim > limit {
            let scale = limit as f32 / max_dim as f32;
            let pw = ((saved_size.0 as f32 * scale).round() as u32).max(1);
            let ph = ((saved_size.1 as f32 * scale).round() as u32).max(1);
            let resized = imageops::resize(
                image_to_rgba(full_image).as_ref(),
                pw,
                ph,
                FilterType::Triangle,
            );
            (resized, pw as f32 / saved_size.0 as f32)
        } else {
            (image_to_rgba(full_image).into_owned(), 1.0)
        };
        self.preview_base = preview_base;
        self.logical_base_size = saved_size;
        self.preview_scale = preview_scale;
        self.live_straighten = None;
        self.ops.clear();
        self.redo_stack.clear();
    }

    pub fn render_preview(&self) -> RgbaImage {
        let effective = self.effective_ops();
        if (self.preview_scale - 1.0).abs() < 1e-4 {
            return apply_ops(&self.preview_base, &effective);
        }
        let scaled = scale_ops_for_preview(&effective, self.logical_base_size, &self.preview_base);
        apply_ops(&self.preview_base, &scaled)
    }

    pub fn render_full(&self, base: &DynamicImage) -> RgbaImage {
        let effective = self.effective_ops();
        apply_ops(image_to_rgba(base).as_ref(), &effective)
    }

    pub fn effective_ops(&self) -> Vec<EditOp> {
        let mut effective = self.ops.clone();
        if let Some(degrees) = self.live_straighten {
            let trailing = matches!(effective.last(), Some(EditOp::Straighten { .. }));
            if degrees.abs() < 0.05 {
                if trailing {
                    effective.pop();
                }
            } else {
                let op = EditOp::Straighten {
                    degrees,
                    dark_background: self.straighten_dark_bg,
                };
                if trailing {
                    if let Some(last) = effective.last_mut() {
                        *last = op;
                    }
                } else {
                    effective.push(op);
                }
            }
        }
        effective
    }
}

pub fn image_to_rgba(image: &DynamicImage) -> Cow<'_, RgbaImage> {
    match image {
        DynamicImage::ImageRgba8(rgba) => Cow::Borrowed(rgba),
        other => Cow::Owned(other.to_rgba8()),
    }
}

pub fn rgba_has_alpha(rgba: &RgbaImage) -> bool {
    rgba.as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[3] < 255)
}

pub fn output_dimensions(base_size: (u32, u32), ops: &[EditOp]) -> (u32, u32) {
    let (mut w, mut h) = base_size;
    for &op in ops {
        match op {
            EditOp::Crop(rect) => {
                let clamped = rect.clamped(w, h);
                w = clamped.width;
                h = clamped.height;
            }
            EditOp::Rotate90 { .. } => {
                (w, h) = (h, w);
            }
            EditOp::Straighten { degrees, .. } => {
                (w, h) = straighten_dimensions(w, h, degrees);
            }
            EditOp::FlipH
            | EditOp::FlipV
            | EditOp::Rect { .. }
            | EditOp::Arrow { .. }
            | EditOp::Pixelate { .. } => {}
        }
    }
    (w, h)
}

fn scale_ops_for_preview(
    ops: &[EditOp],
    logical_base: (u32, u32),
    preview_base: &RgbaImage,
) -> Vec<EditOp> {
    let mut logical = logical_base;
    let mut preview = preview_base.dimensions();
    let mut out = Vec::with_capacity(ops.len());

    for &op in ops {
        let sx = preview.0 as f32 / logical.0.max(1) as f32;
        let sy = preview.1 as f32 / logical.1.max(1) as f32;
        let s_avg = (sx + sy) * 0.5;
        let scaled = match op {
            EditOp::Crop(rect) => {
                let c = rect.clamped(logical.0, logical.1);
                let px = (c.x as f32 * sx).round() as u32;
                let py = (c.y as f32 * sy).round() as u32;
                let pw = ((c.width as f32 * sx).round() as u32).max(1);
                let ph = ((c.height as f32 * sy).round() as u32).max(1);
                EditOp::Crop(CropRect {
                    x: px,
                    y: py,
                    width: pw,
                    height: ph,
                })
            }
            EditOp::Rotate90 { clockwise } => EditOp::Rotate90 { clockwise },
            EditOp::FlipH => EditOp::FlipH,
            EditOp::FlipV => EditOp::FlipV,
            EditOp::Straighten {
                degrees,
                dark_background,
            } => EditOp::Straighten {
                degrees,
                dark_background,
            },
            EditOp::Rect {
                x0,
                y0,
                x1,
                y1,
                color,
                thickness,
            } => EditOp::Rect {
                x0: (x0 as f32 * sx).round() as i32,
                y0: (y0 as f32 * sy).round() as i32,
                x1: (x1 as f32 * sx).round() as i32,
                y1: (y1 as f32 * sy).round() as i32,
                color,
                thickness: ((thickness as f32 * s_avg).round() as u32).max(1),
            },
            EditOp::Arrow {
                x0,
                y0,
                x1,
                y1,
                color,
                thickness,
            } => EditOp::Arrow {
                x0: (x0 as f32 * sx).round() as i32,
                y0: (y0 as f32 * sy).round() as i32,
                x1: (x1 as f32 * sx).round() as i32,
                y1: (y1 as f32 * sy).round() as i32,
                color,
                thickness: ((thickness as f32 * s_avg).round() as u32).max(1),
            },
            EditOp::Pixelate {
                x0,
                y0,
                x1,
                y1,
                block_size,
            } => EditOp::Pixelate {
                x0: (x0 as f32 * sx).round() as i32,
                y0: (y0 as f32 * sy).round() as i32,
                x1: (x1 as f32 * sx).round() as i32,
                y1: (y1 as f32 * sy).round() as i32,
                block_size: ((block_size as f32 * s_avg).round() as u32).max(2),
            },
        };
        logical = output_dimensions(logical, &[op]);
        preview = output_dimensions(preview, &[scaled]);
        out.push(scaled);
    }
    out
}

pub fn apply_ops(base: &RgbaImage, ops: &[EditOp]) -> RgbaImage {
    let mut current = base.clone();
    for &op in ops {
        if current.width() == 0 || current.height() == 0 {
            break;
        }
        match op {
            EditOp::Crop(rect) => {
                let c = rect.clamped(current.width(), current.height());
                if c.width > 0 && c.height > 0 {
                    current = imageops::crop_imm(&current, c.x, c.y, c.width, c.height).to_image();
                }
            }
            EditOp::Rotate90 { clockwise } => {
                current = if clockwise {
                    imageops::rotate90(&current)
                } else {
                    imageops::rotate270(&current)
                };
            }
            EditOp::FlipH => {
                current = imageops::flip_horizontal(&current);
            }
            EditOp::FlipV => {
                current = imageops::flip_vertical(&current);
            }
            EditOp::Straighten {
                degrees,
                dark_background,
            } => {
                current = straighten_image(&current, degrees, dark_background);
            }
            EditOp::Rect {
                x0,
                y0,
                x1,
                y1,
                color,
                thickness,
            } => draw_rect(&mut current, x0, y0, x1, y1, color, thickness),
            EditOp::Arrow {
                x0,
                y0,
                x1,
                y1,
                color,
                thickness,
            } => draw_arrow(&mut current, x0, y0, x1, y1, color, thickness),
            EditOp::Pixelate {
                x0,
                y0,
                x1,
                y1,
                block_size,
            } => pixelate_region(&mut current, x0, y0, x1, y1, block_size),
        }
    }
    current
}

pub fn straighten_dimensions(width: u32, height: u32, degrees: f32) -> (u32, u32) {
    let clamped = degrees.clamp(-45.0, 45.0);
    if clamped.abs() < 0.05 || width == 0 || height == 0 {
        return (width, height);
    }
    let rad = clamped.to_radians();
    let cos = rad.cos().abs();
    let sin = rad.sin().abs();
    let w = (width as f32 * cos + height as f32 * sin).round().max(1.0) as u32;
    let h = (width as f32 * sin + height as f32 * cos).round().max(1.0) as u32;
    (w, h)
}

fn straighten_image(src: &RgbaImage, degrees: f32, dark_background: bool) -> RgbaImage {
    let clamped = degrees.clamp(-45.0, 45.0);
    let (sw, sh) = src.dimensions();
    if clamped.abs() < 0.05 || sw == 0 || sh == 0 {
        return src.clone();
    }
    let (dw, dh) = straighten_dimensions(sw, sh, clamped);
    let bg = if dark_background {
        DARK_BG_RGBA
    } else {
        [0, 0, 0, 0]
    };
    let mut dst = RgbaImage::from_pixel(dw, dh, Rgba(bg));
    let rad = clamped.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let scx = (sw as f32 - 1.0) * 0.5;
    let scy = (sh as f32 - 1.0) * 0.5;
    let dcx = (dw as f32 - 1.0) * 0.5;
    let dcy = (dh as f32 - 1.0) * 0.5;
    let max_sx = (sw - 1) as f32;
    let max_sy = (sh - 1) as f32;
    let src_raw = src.as_raw();
    let dst_raw = dst.as_mut();

    for dy in 0..dh {
        let ry = dy as f32 - dcy;
        for dx in 0..dw {
            let rx = dx as f32 - dcx;
            let sx = scx + rx * cos + ry * sin;
            let sy = scy - rx * sin + ry * cos;
            if sx < -0.5 || sx > max_sx + 0.5 || sy < -0.5 || sy > max_sy + 0.5 {
                continue;
            }
            let cov_x = edge_coverage(sx, max_sx);
            let cov_y = edge_coverage(sy, max_sy);
            let cov = (cov_x * cov_y).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let sampled = sample_bilinear(
                src_raw,
                sw,
                sh,
                sx.clamp(0.0, max_sx),
                sy.clamp(0.0, max_sy),
            );
            let out_px = if cov >= 0.999 {
                sampled
            } else if dark_background {
                lerp_rgba(bg, sampled, cov)
            } else {
                [
                    sampled[0],
                    sampled[1],
                    sampled[2],
                    (sampled[3] as f32 * cov).round().clamp(0.0, 255.0) as u8,
                ]
            };
            let idx = ((dy * dw + dx) * 4) as usize;
            dst_raw[idx..idx + 4].copy_from_slice(&out_px);
        }
    }
    dst
}

fn edge_coverage(coord: f32, max_coord: f32) -> f32 {
    if coord < 0.0 {
        (coord + 0.5) * 2.0
    } else if coord > max_coord {
        ((max_coord + 0.5) - coord) * 2.0
    } else {
        1.0
    }
}

fn sample_bilinear(raw: &[u8], w: u32, h: u32, sx: f32, sy: f32) -> [u8; 4] {
    let x0 = (sx.floor() as u32).min(w - 1);
    let y0 = (sy.floor() as u32).min(h - 1);
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;

    let p = |x: u32, y: u32| -> [f32; 4] {
        let i = ((y * w + x) * 4) as usize;
        [
            raw[i] as f32,
            raw[i + 1] as f32,
            raw[i + 2] as f32,
            raw[i + 3] as f32,
        ]
    };
    let p00 = p(x0, y0);
    let p10 = p(x1, y0);
    let p01 = p(x0, y1);
    let p11 = p(x1, y1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let alpha = p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11;
    if p00[3] == 255.0 && p10[3] == 255.0 && p01[3] == 255.0 && p11[3] == 255.0 {
        let r = p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11;
        let g = p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11;
        let b = p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11;
        [
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
            255,
        ]
    } else if alpha <= 0.5 {
        [0, 0, 0, 0]
    } else {
        let premul = |c: usize| {
            (p00[c] * p00[3] * w00
                + p10[c] * p10[3] * w10
                + p01[c] * p01[3] * w01
                + p11[c] * p11[3] * w11)
                / alpha
        };
        [
            premul(0).round().clamp(0.0, 255.0) as u8,
            premul(1).round().clamp(0.0, 255.0) as u8,
            premul(2).round().clamp(0.0, 255.0) as u8,
            alpha.round().clamp(0.0, 255.0) as u8,
        ]
    }
}

fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[1] as f32 * inv + b[1] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[2] as f32 * inv + b[2] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[3] as f32 * inv + b[3] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

fn draw_rect(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 4],
    thickness: u32,
) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || color[3] == 0 {
        return;
    }
    let left = x0.min(x1).clamp(0, w as i32 - 1);
    let right = x0.max(x1).clamp(0, w as i32 - 1);
    let top = y0.min(y1).clamp(0, h as i32 - 1);
    let bottom = y0.max(y1).clamp(0, h as i32 - 1);
    if right <= left || bottom <= top {
        return;
    }
    let t = (thickness.max(1) as i32).min((right - left + 1).min(bottom - top + 1));
    let half = t / 2;
    let outer_l = (left - half).clamp(0, w as i32 - 1);
    let outer_r = (right + (t - 1 - half)).clamp(0, w as i32 - 1);
    let outer_t = (top - half).clamp(0, h as i32 - 1);
    let outer_b = (bottom + (t - 1 - half)).clamp(0, h as i32 - 1);
    let inner_l = outer_l + t;
    let inner_r = outer_r - t + 1;
    let inner_t = outer_t + t;
    let inner_b = outer_b - t + 1;

    for y in outer_t..=outer_b {
        for x in outer_l..=outer_r {
            let inside_hole = x >= inner_l && x < inner_r && y >= inner_t && y < inner_b;
            if !inside_hole {
                blend_pixel(img, x as u32, y as u32, color, 1.0);
            }
        }
    }
}

fn draw_arrow(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 4],
    thickness: u32,
) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || color[3] == 0 {
        return;
    }
    let ax = x0 as f32;
    let ay = y0 as f32;
    let bx = x1 as f32;
    let by = y1 as f32;
    let dx = bx - ax;
    let dy = by - ay;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let t = thickness.max(1) as f32;
    let radius = t * 0.5;
    let head_len = (t * 3.6).min(len * 0.5).max(3.0);
    let head_half = head_len * 0.54;
    let base_x = bx - ux * head_len;
    let base_y = by - uy * head_len;
    let shaft_end_x = bx - ux * (head_len * 0.72);
    let shaft_end_y = by - uy * (head_len * 0.72);

    let wing1 = (base_x + px * head_half, base_y + py * head_half);
    let wing2 = (base_x - px * head_half, base_y - py * head_half);

    let min_x =
        ax.min(bx)
            .min(wing1.0)
            .min(wing2.0)
            .floor()
            .sub_clamp(radius + 2.0, 0.0, (w - 1) as f32) as u32;
    let max_x = ax
        .max(bx)
        .max(wing1.0)
        .max(wing2.0)
        .ceil()
        .add_clamp(radius + 2.0, (w - 1) as f32) as u32;
    let min_y =
        ay.min(by)
            .min(wing1.1)
            .min(wing2.1)
            .floor()
            .sub_clamp(radius + 2.0, 0.0, (h - 1) as f32) as u32;
    let max_y = ay
        .max(by)
        .max(wing1.1)
        .max(wing2.1)
        .ceil()
        .add_clamp(radius + 2.0, (h - 1) as f32) as u32;

    let sx = shaft_end_x - ax;
    let sy = shaft_end_y - ay;
    let shaft_len_sq = (sx * sx + sy * sy).max(1e-5);

    for y in min_y..=max_y {
        let fy = y as f32;
        for x in min_x..=max_x {
            let fx = x as f32;
            let proj = (((fx - ax) * sx + (fy - ay) * sy) / shaft_len_sq).clamp(0.0, 1.0);
            let cx = ax + sx * proj;
            let cy = ay + sy * proj;
            let dist_shaft = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let shaft_cov = (radius + 0.5 - dist_shaft).clamp(0.0, 1.0);
            let head_cov = triangle_coverage((fx, fy), (bx, by), wing1, wing2);
            let cov = shaft_cov.max(head_cov);
            if cov > 0.0 {
                blend_pixel(img, x, y, color, cov);
            }
        }
    }
}

trait ClampFloatExt {
    fn sub_clamp(self, delta: f32, min: f32, max: f32) -> f32;
    fn add_clamp(self, delta: f32, max: f32) -> f32;
}

impl ClampFloatExt for f32 {
    fn sub_clamp(self, delta: f32, min: f32, max: f32) -> f32 {
        (self - delta).clamp(min, max)
    }

    fn add_clamp(self, delta: f32, max: f32) -> f32 {
        (self + delta).min(max)
    }
}

fn triangle_coverage(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let signed_dist = |p0: (f32, f32), p1: (f32, f32)| -> f32 {
        let ex = p1.0 - p0.0;
        let ey = p1.1 - p0.1;
        let len = (ex * ex + ey * ey).sqrt().max(1e-5);
        ((p.0 - p0.0) * ey - (p.1 - p0.1) * ex) / len
    };
    let d1 = signed_dist(a, b);
    let d2 = signed_dist(b, c);
    let d3 = signed_dist(c, a);
    // Asegúrate de aceptar ambos devanados evaluando la orientación de los bordes.
    let orient = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let sign = if orient >= 0.0 { -1.0 } else { 1.0 };
    let min_inside = (d1 * sign).min(d2 * sign).min(d3 * sign);
    (min_inside + 0.5).clamp(0.0, 1.0)
}

fn blend_pixel(img: &mut RgbaImage, x: u32, y: u32, color: [u8; 4], coverage: f32) {
    let src_a = (color[3] as f32 / 255.0) * coverage;
    if src_a <= 0.0 {
        return;
    }
    let dst = img.get_pixel_mut(x, y);
    if src_a >= 0.999 {
        *dst = Rgba([color[0], color[1], color[2], 255]);
        return;
    }
    let dst_a = dst[3] as f32 / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 1e-5 {
        *dst = Rgba([0, 0, 0, 0]);
        return;
    }
    let inv = dst_a * (1.0 - src_a);
    let ch = |i: usize| -> u8 {
        ((color[i] as f32 * src_a + dst[i] as f32 * inv) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    *dst = Rgba([
        ch(0),
        ch(1),
        ch(2),
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ]);
}

fn pixelate_region(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, block_size: u32) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let min_x = x0.min(x1).clamp(0, w as i32) as u32;
    let max_x = x0.max(x1).clamp(0, w as i32) as u32;
    let min_y = y0.min(y1).clamp(0, h as i32) as u32;
    let max_y = y0.max(y1).clamp(0, h as i32) as u32;
    if max_x <= min_x || max_y <= min_y {
        return;
    }
    let bs = block_size.max(2);
    let raw = img.as_mut();
    let stride = w as usize * 4;

    let mut by = min_y;
    while by < max_y {
        let ey = (by + bs).min(max_y);
        let mut bx = min_x;
        while bx < max_x {
            let ex = (bx + bs).min(max_x);
            let mut sum = [0u64; 4];
            let count = u64::from(ex - bx) * u64::from(ey - by);
            for y in by..ey {
                let row = y as usize * stride;
                for x in bx..ex {
                    let idx = row + x as usize * 4;
                    sum[0] += u64::from(raw[idx]);
                    sum[1] += u64::from(raw[idx + 1]);
                    sum[2] += u64::from(raw[idx + 2]);
                    sum[3] += u64::from(raw[idx + 3]);
                }
            }
            let avg = [
                (sum[0] / count) as u8,
                (sum[1] / count) as u8,
                (sum[2] / count) as u8,
                (sum[3] / count) as u8,
            ];
            for y in by..ey {
                let row = y as usize * stride;
                for x in bx..ex {
                    let idx = row + x as usize * 4;
                    raw[idx..idx + 4].copy_from_slice(&avg);
                }
            }
            bx = ex;
        }
        by = ey;
    }
}

pub fn rgba_to_rgb_over_dark(rgba: &RgbaImage) -> RgbImage {
    let (w, h) = rgba.dimensions();
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba.pixels() {
        let a = px[3];
        if a == 255 {
            rgb.extend_from_slice(&[px[0], px[1], px[2]]);
        } else if a == 0 {
            rgb.extend_from_slice(&DARK_BG_RGB);
        } else {
            let alpha = f32::from(a) / 255.0;
            let inv = 1.0 - alpha;
            rgb.push((f32::from(px[0]) * alpha + f32::from(DARK_BG_RGB[0]) * inv).round() as u8);
            rgb.push((f32::from(px[1]) * alpha + f32::from(DARK_BG_RGB[1]) * inv).round() as u8);
            rgb.push((f32::from(px[2]) * alpha + f32::from(DARK_BG_RGB[2]) * inv).round() as u8);
        }
    }
    RgbImage::from_raw(w, h, rgb).expect("Dimensiones RGB válidas")
}

pub fn save_image_atomic(
    base: &DynamicImage,
    ops: &[EditOp],
    dest: &Path,
) -> Result<(RgbaImage, SaveFormat, u64), String> {
    let format = SaveFormat::from_path(dest).ok_or_else(|| {
        "Formato no compatible para guardar; usa PNG, JPEG, WebP o BMP".to_owned()
    })?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        return Err("La carpeta de destino no existe".to_owned());
    }

    let rendered = apply_ops(image_to_rgba(base).as_ref(), ops);
    let (tmp_path, file) = create_temp_file_in(parent, format.extension())?;
    let write_result = encode_image(&rendered, format, file);
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("No se pudo reemplazar el archivo destino · {err}"));
    }

    let bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    Ok((rendered, format, bytes))
}

fn create_temp_file_in(dir: &Path, ext: &str) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".fastview-tmp-{pid}-{seq}.{ext}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "No se pudo crear archivo temporal en {} · {err}",
                    dir.display()
                ));
            }
        }
    }
    Err("No se pudo reservar un archivo temporal único".to_owned())
}

fn encode_image(rgba: &RgbaImage, format: SaveFormat, file: File) -> Result<(), String> {
    let (w, h) = rgba.dimensions();
    let mut writer = BufWriter::new(file);
    match format {
        SaveFormat::Png => PngEncoder::new(&mut writer)
            .write_image(rgba.as_raw(), w, h, ExtendedColorType::Rgba8)
            .map_err(|e| format!("Error al codificar PNG · {e}"))?,
        SaveFormat::WebP => WebPEncoder::new_lossless(&mut writer)
            .encode(rgba.as_raw(), w, h, ExtendedColorType::Rgba8)
            .map_err(|e| format!("Error al codificar WebP · {e}"))?,
        SaveFormat::Jpeg => {
            let rgb = rgba_to_rgb_over_dark(rgba);
            JpegEncoder::new_with_quality(&mut writer, 92)
                .write_image(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                .map_err(|e| format!("Error al codificar JPEG · {e}"))?;
        }
        SaveFormat::Bmp => {
            let rgb = rgba_to_rgb_over_dark(rgba);
            BmpEncoder::new(&mut writer)
                .encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                .map_err(|e| format!("Error al codificar BMP · {e}"))?;
        }
    }
    use std::io::Write;
    writer
        .flush()
        .map_err(|e| format!("Error al vaciar el búfer de escritura · {e}"))?;
    let file = writer
        .into_inner()
        .map_err(|e| format!("Error al cerrar el escritor · {e}"))?;
    file.sync_all()
        .map_err(|e| format!("Error al sincronizar en disco · {e}"))?;
    Ok(())
}

pub fn pick_save_as_path(frame: &eframe::Frame, current_path: &Path) -> Option<PathBuf> {
    let current_format = SaveFormat::from_path(current_path).unwrap_or(SaveFormat::Png);
    let stem = current_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("imagen");
    let suggested_name = format!("{stem}.{}", current_format.extension());

    let mut dialog = rfd::FileDialog::new()
        .set_parent(frame)
        .set_title("Guardar imagen como")
        .set_file_name(suggested_name);
    if let Some(dir) = current_path.parent() {
        dialog = dialog.set_directory(dir);
    }

    let filters: &[(&str, &[&str])] = match current_format {
        SaveFormat::Png => &[
            ("Imagen PNG", &["png"]),
            ("Imagen JPEG", &["jpg", "jpeg"]),
            ("Imagen WebP", &["webp"]),
            ("Mapa de bits BMP", &["bmp"]),
        ],
        SaveFormat::Jpeg => &[
            ("Imagen JPEG", &["jpg", "jpeg"]),
            ("Imagen PNG", &["png"]),
            ("Imagen WebP", &["webp"]),
            ("Mapa de bits BMP", &["bmp"]),
        ],
        SaveFormat::WebP => &[
            ("Imagen WebP", &["webp"]),
            ("Imagen PNG", &["png"]),
            ("Imagen JPEG", &["jpg", "jpeg"]),
            ("Mapa de bits BMP", &["bmp"]),
        ],
        SaveFormat::Bmp => &[
            ("Mapa de bits BMP", &["bmp"]),
            ("Imagen PNG", &["png"]),
            ("Imagen JPEG", &["jpg", "jpeg"]),
            ("Imagen WebP", &["webp"]),
        ],
    };
    for &(name, exts) in filters {
        dialog = dialog.add_filter(name, exts);
    }

    dialog.save_file().map(|mut path| {
        if path.extension().is_none() {
            path.set_extension(current_format.extension());
        }
        path
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rgba(w: u32, h: u32) -> RgbaImage {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(
                    x,
                    y,
                    Rgba([
                        ((x * 37) % 255) as u8,
                        ((y * 53) % 255) as u8,
                        (((x + y) * 19) % 255) as u8,
                        255,
                    ]),
                );
            }
        }
        img
    }

    #[test]
    fn undo_redo_and_revert_manage_op_stack() {
        let base = DynamicImage::ImageRgba8(sample_rgba(120, 80));
        let mut session = EditorSession::new(&base, Path::new("foto.png"), 2048);
        assert!(!session.is_dirty());
        assert!(!session.can_undo());
        assert!(!session.can_redo());

        session.push(EditOp::FlipH);
        session.push(EditOp::Rotate90 { clockwise: true });
        assert!(session.is_dirty());
        assert_eq!(session.ops().len(), 2);
        assert_eq!(session.logical_dimensions(), (80, 120));

        assert!(session.undo());
        assert_eq!(session.ops().len(), 1);
        assert_eq!(session.logical_dimensions(), (120, 80));
        assert!(session.can_redo());

        assert!(session.redo());
        assert_eq!(session.ops().len(), 2);
        assert_eq!(session.logical_dimensions(), (80, 120));
        assert!(!session.can_redo());

        session.push(EditOp::FlipV);
        assert!(!session.can_redo());
        assert!(session.revert());
        assert!(!session.is_dirty());
        assert_eq!(session.logical_dimensions(), (120, 80));
    }

    #[test]
    fn crop_clamping_and_aspect_ratios_avoid_empty_or_out_of_bounds_rects() {
        let base = sample_rgba(100, 60);
        let out_of_bounds = CropRect {
            x: 90,
            y: 50,
            width: 80,
            height: 40,
        };
        assert_eq!(
            out_of_bounds.clamped(100, 60),
            CropRect {
                x: 90,
                y: 50,
                width: 10,
                height: 10,
            }
        );

        let zero_rect = CropRect::from_points(200, 200, 200, 200, 100, 60);
        assert_eq!(
            zero_rect,
            CropRect {
                x: 99,
                y: 59,
                width: 1,
                height: 1,
            }
        );

        let cropped = apply_ops(
            &base,
            &[
                EditOp::Crop(out_of_bounds),
                EditOp::Crop(CropRect {
                    x: 999,
                    y: 999,
                    width: 0,
                    height: 0,
                }),
            ],
        );
        assert_eq!(cropped.dimensions(), (1, 1));

        assert_eq!(AspectRatio::Free.ratio((100, 60)), None);
        assert!((AspectRatio::Original.ratio((160, 80)).unwrap() - 2.0).abs() < 1e-5);
        assert!((AspectRatio::R16_9.ratio((100, 60)).unwrap() - (16.0 / 9.0)).abs() < 1e-5);
        assert!((AspectRatio::R4_5.ratio((100, 60)).unwrap() - 0.8).abs() < 1e-5);
    }

    #[test]
    fn transforms_rotate_flip_and_straighten_preserve_bounds_and_clean_bg() {
        let mut img = RgbaImage::from_pixel(40, 20, Rgba([200, 100, 50, 255]));
        img.put_pixel(0, 0, Rgba([10, 20, 30, 255]));

        let flipped_h = apply_ops(&img, &[EditOp::FlipH]);
        assert_eq!(flipped_h.get_pixel(39, 0).0, [10, 20, 30, 255]);

        let flipped_v = apply_ops(&img, &[EditOp::FlipV]);
        assert_eq!(flipped_v.get_pixel(0, 19).0, [10, 20, 30, 255]);

        let rotated = apply_ops(&img, &[EditOp::Rotate90 { clockwise: true }]);
        assert_eq!(rotated.dimensions(), (20, 40));
        assert_eq!(rotated.get_pixel(19, 0).0, [10, 20, 30, 255]);

        let straightened_transp = apply_ops(
            &img,
            &[EditOp::Straighten {
                degrees: 20.0,
                dark_background: false,
            }],
        );
        assert_eq!(
            straightened_transp.dimensions(),
            output_dimensions(
                (40, 20),
                &[EditOp::Straighten {
                    degrees: 20.0,
                    dark_background: false,
                }]
            )
        );
        assert_eq!(straightened_transp.get_pixel(0, 0).0, [0, 0, 0, 0]);

        let straightened_dark = apply_ops(
            &img,
            &[EditOp::Straighten {
                degrees: -20.0,
                dark_background: true,
            }],
        );
        assert_eq!(straightened_dark.get_pixel(0, 0).0, DARK_BG_RGBA);
    }

    #[test]
    fn pixelate_averages_blocks_and_leaves_outside_pixels_intact() {
        let mut img = RgbaImage::from_pixel(8, 8, Rgba([10, 20, 30, 255]));
        for y in 0..4 {
            for x in 0..4 {
                let val = if (x + y) % 2 == 0 { 100 } else { 200 };
                img.put_pixel(x, y, Rgba([val, val, val, 255]));
            }
        }
        let out = apply_ops(
            &img,
            &[EditOp::Pixelate {
                x0: 0,
                y0: 0,
                x1: 4,
                y1: 4,
                block_size: 4,
            }],
        );
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(out.get_pixel(x, y).0, [150, 150, 150, 255]);
            }
        }
        assert_eq!(out.get_pixel(6, 6).0, [10, 20, 30, 255]);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("editor-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn atomic_save_writes_all_supported_formats_and_leaves_no_temp_files() {
        let dir = TempDir::new("atomic");
        let base = DynamicImage::ImageRgba8(sample_rgba(24, 16));
        let ops = vec![
            EditOp::Crop(CropRect {
                x: 2,
                y: 2,
                width: 16,
                height: 12,
            }),
            EditOp::Rect {
                x0: 1,
                y0: 1,
                x1: 10,
                y1: 8,
                color: [239, 68, 68, 255],
                thickness: 2,
            },
            EditOp::Arrow {
                x0: 2,
                y0: 10,
                x1: 14,
                y1: 2,
                color: [110, 218, 206, 255],
                thickness: 2,
            },
        ];

        for ext in ["png", "jpg", "webp", "bmp"] {
            let dest = dir.0.join(format!("out.{ext}"));
            fs::write(&dest, b"original-placeholder").unwrap();

            let (rendered, fmt, bytes) = save_image_atomic(&base, &ops, &dest).unwrap();
            assert_eq!(rendered.dimensions(), (16, 12));
            assert_eq!(fmt.extension(), ext);
            assert!(bytes > 0);

            let reloaded = image::open(&dest).unwrap();
            assert_eq!((reloaded.width(), reloaded.height()), (16, 12));
        }

        let bad_dest = dir.0.join("bad.gif");
        assert!(save_image_atomic(&base, &ops, &bad_dest).is_err());

        let leftovers: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".fastview-tmp-")
            })
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn render_full_applies_session_ops_for_clipboard_copy() {
        let base = DynamicImage::ImageRgba8(sample_rgba(32, 16));
        let mut session = EditorSession::new(&base, Path::new("foto.png"), 2048);
        session.push(EditOp::Crop(CropRect {
            x: 4,
            y: 2,
            width: 12,
            height: 8,
        }));
        session.push(EditOp::Rotate90 { clockwise: true });
        let rendered = session.render_full(&base);
        let expected = apply_ops(image_to_rgba(&base).as_ref(), session.ops());
        assert_eq!(rendered.dimensions(), (8, 12));
        assert_eq!(rendered.as_raw(), expected.as_raw());
    }
}
