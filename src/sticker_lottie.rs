//! Кадры Lottie: разбирает библиотека velato, рисует на процессоре vello_cpu.

use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use serde_json::Value;
use velato::{
    Composition, RenderSink, Renderer,
    model::{ImageAsset, fixed},
};
use vello_cpu::{
    Pixmap, RenderContext, Resources,
    kurbo::{Affine, BezPath, Shape},
    peniko::{BlendMode, Brush, Fill},
};

/// Слоёв рисования друг внутри друга (маски, трафареты): каждый занимает память.
const MAX_NESTING: usize = 32;
/// Дальше этого от холста (в пикселях) и толще этого ничего настоящего не бывает,
/// а разбиение таких кривых на отрезки съело бы всю память.
const FAR: f64 = 1e5;
const THICK: f64 = 1e4;

pub struct Lottie {
    composition: Composition,
    renderer: Renderer,
    context: RenderContext,
    resources: Resources,
    scale: f64,
    width: u16,
    height: u16,
}

impl Lottie {
    /// `json` уже прошёл `sticker_check::lottie`; `side` — большая сторона кадра в пикселях.
    pub fn new(mut json: Value, side: u16) -> Result<Self> {
        crate::sticker_fix::lottie(&mut json)?;
        let composition = Composition::from_json(json)?;
        let (w, h) = (composition.width as f64, composition.height as f64);
        let scale = side as f64 / w.max(h);
        let (width, height) = ((w * scale).round().max(1.0) as u16, (h * scale).round().max(1.0) as u16);
        Ok(Self {
            composition,
            renderer: Renderer::new(),
            context: RenderContext::new(width, height),
            resources: Resources::new(),
            scale,
            width,
            height,
        })
    }

    /// Первый и следующий за последним кадры и их частота.
    pub fn frames(&self) -> (f64, f64, f64) {
        (self.composition.frames.start, self.composition.frames.end, self.composition.frame_rate)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width.into(), self.height.into())
    }

    /// Кадр `at` в RGBA с умножением на прозрачность. Дольше `limit` не рисуется.
    pub fn render(&mut self, at: f64, limit: Duration) -> Result<Vec<u8>> {
        self.context.reset();
        let mut sink = Sink { context: &mut self.context, deadline: Instant::now() + limit, nesting: 0, refused: None };
        self.renderer.try_append(&self.composition, at, Affine::scale(self.scale), 1.0, &mut sink)?;
        if let Some(why) = sink.refused {
            anyhow::bail!(why);
        }
        ensure!(sink.nesting == 0, "незакрытые слои");
        let mut pixmap = Pixmap::new(self.width, self.height);
        self.context.flush();
        self.context.render(&mut pixmap, &mut self.resources);
        Ok(pixmap.data_as_u8_slice().to_vec())
    }
}

/// Переводит команды velato в команды vello_cpu и следит, чтобы файл не потребовал лишнего.
struct Sink<'a> {
    context: &'a mut RenderContext,
    deadline: Instant,
    nesting: usize,
    /// Почему кадр брошен; после этого рисование не продолжается.
    refused: Option<&'static str>,
}

impl Sink<'_> {
    /// Контур, если его можно рисовать.
    fn path(&mut self, transform: Affine, shape: &impl Shape) -> Option<BezPath> {
        if self.refused.is_some() {
            return None;
        }
        if Instant::now() >= self.deadline {
            self.refused = Some("кадр рисуется слишком долго");
            return None;
        }
        let path = shape.to_path(0.1);
        // NaN тоже не проходит: сравнение с ним всегда ложно.
        let near = |p: &BezPath, far: f64| {
            let b = p.control_box();
            [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.abs() < far)
        };
        if near(&path, FAR * 100.0) && near(&(transform * path.clone()), FAR) {
            Some(path)
        } else {
            self.refused = Some("контур далеко за холстом");
            None
        }
    }

    fn layer(&mut self, blend: Option<BlendMode>, alpha: Option<f32>, transform: Affine, shape: &impl Shape) {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            self.refused = Some("слишком много вложенных слоёв");
        }
        if let Some(path) = self.path(transform, shape) {
            self.context.set_transform(transform);
            self.context.set_fill_rule(Fill::NonZero);
            self.context.push_layer(Some(&path), blend, alpha, None, None);
        }
    }
}

impl RenderSink for Sink<'_> {
    fn push_layer(&mut self, blend: impl Into<BlendMode>, alpha: f32, transform: Affine, shape: &impl Shape) {
        self.layer(Some(blend.into()), Some(alpha), transform, shape);
    }

    fn push_clip_layer(&mut self, transform: Affine, shape: &impl Shape) {
        self.layer(None, None, transform, shape);
    }

    fn pop_layer(&mut self) {
        self.nesting = self.nesting.saturating_sub(1);
        if self.refused.is_none() {
            self.context.pop_layer();
        }
    }

    fn draw(&mut self, stroke: Option<&fixed::Stroke>, transform: Affine, brush: &fixed::Brush, shape: &impl Shape) {
        let Some(path) = self.path(transform, shape) else { return };
        self.context.set_transform(transform);
        match brush {
            Brush::Solid(color) => self.context.set_paint(*color),
            Brush::Gradient(gradient) => self.context.set_paint(gradient.clone()),
            Brush::Image(_) => return,
        }
        let Some(stroke) = stroke else {
            self.context.set_fill_rule(Fill::NonZero);
            self.context.fill_path(&path);
            return;
        };
        let [a, b, c, d, ..] = transform.as_coeffs();
        let thickness = stroke.width * a.hypot(b).max(c.hypot(d));
        if !(stroke.width.abs() < FAR && thickness.abs() < THICK) {
            self.refused = Some("слишком толстая линия");
            return;
        }
        let mut stroke = stroke.clone();
        stroke.miter_limit = stroke.miter_limit.clamp(0.0, 100.0);
        self.context.set_stroke(stroke);
        self.context.stroke_path(&path);
    }

    /// Картинки внутри стикера отсекает `sticker_check`.
    fn draw_image(&mut self, _: &ImageAsset, _: Affine, _: f64) {}
}
