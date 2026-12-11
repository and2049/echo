//! The immersive view's backdrop: every color it paints, derived from the playing cover.
//!
//! Three layers, each ignorant of the next:
//!
//! 1. [`CoverPalette`] — what the cover is made of: its few prominent colors, from pixels
//!    (`palette.rs`). Pure math, no gpui.
//! 2. [`ImmersiveColors`] — the roles the view paints with (background, text, accent, wash),
//!    derived from the palette by fixed formulas so text is always readable on the base. A
//!    light cover flips the whole set to a light [`Tone`]: pale base, dark text.
//! 3. The modes — the picture behind everything, one module each with the same entry point,
//!    a [`Painter`]: the picture at a loop phase for a palette, over the view's base color, for
//!    the tone. [`painter`] is the one place that maps a [`BackdropMode`] (the name the config
//!    saves and `:backdrop` takes) to its module. A new mode is a variant there, a module here
//!    with a `paint`, and one arm in [`painter`]; a mode that needs helpers is a folder whose
//!    `mod.rs` holds that `paint`. Modes clamp their colors to [`Tone::shape_luminance`] and
//!    settle their bottom toward the base so the lyrics stay readable.
//!
//! Motion costs nothing per frame: a [`Backdrop`] is [`keyframes`] pictures painted once around
//! the loop and uploaded once, and each frame paints the two nearest with the second at a
//! crossfade opacity. Modes paint soft, slow fields, so the crossfade reads as motion.
//! [`BackdropCache`] keeps the last result and the clock. A change of cover, theme fallback or
//! mode switches the colors at once but paints nothing on the UI thread (a nebula keyframe
//! takes a quarter of a second): until the first picture lands the view keeps the previous
//! pictures when they share the tone, else a flat base. The caller runs the [`Build`] off the
//! UI thread, first [`Build::still`], a one-frame stub, then [`Build::run`], the whole loop;
//! [`BackdropCache::install`] swaps each in if nothing changed meanwhile. The textures a
//! rebuild replaces are handed back through [`BackdropCache::release`], because gpui's atlas
//! never evicts on its own.

mod aurora;
mod lights;
mod mesh;
mod nebula;
mod palette;
mod raster;
mod vinyl;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use echo_core::artwork::SharedArtwork;
use echo_core::theme::ResolvedTheme;
use gpui::{Bounds, Hsla, Pixels, RenderImage, Rgba, point, size};

pub use echo_core::config::BackdropMode;
pub use palette::{CoverPalette, Rgb};

use crate::theme::{ToGpui, WINDOW_FG};

/// Every mode's entry point: the picture at `phase`, one trip around the loop in `0..1`, for
/// the cover's palette over the view's base color in its tone. Phase 1 must repeat phase 0.
type Painter = fn(&CoverPalette, Rgb, Tone, f32) -> raster::Raster;

fn painter(mode: BackdropMode) -> Painter {
    match mode {
        BackdropMode::Lights => lights::paint,
        BackdropMode::Mesh => mesh::paint,
        BackdropMode::Aurora => aurora::paint,
        BackdropMode::Vinyl => vinyl::paint,
        BackdropMode::Nebula => nebula::paint,
    }
}

/// Whether the view reads as a dark or a light theme, decided by how light the cover is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Dark,
    Light,
}

/// Covers whose mean luminance reaches this get the light tone.
const LIGHT_COVER: f32 = 0.5;
const DARK_SHAPE_LUMINANCE: (f32, f32) = (0.18, 0.42);
const LIGHT_SHAPE_LUMINANCE: (f32, f32) = (0.55, 0.80);

impl Tone {
    fn of(palette: &CoverPalette) -> Self {
        if palette.average.luminance() >= LIGHT_COVER {
            Self::Light
        } else {
            Self::Dark
        }
    }

    /// The luminance range a mode clamps its colors into: on the dark base they may glow but
    /// never approach the light text, on the pale base never approach the dark text.
    pub fn shape_luminance(self) -> (f32, f32) {
        match self {
            Self::Dark => DARK_SHAPE_LUMINANCE,
            Self::Light => LIGHT_SHAPE_LUMINANCE,
        }
    }
}

impl CoverPalette {
    /// The first `n` of [`CoverPalette::color`], clamped into `tone`'s shape luminance.
    fn shapes(&self, tone: Tone, n: usize) -> Vec<Rgb> {
        let (lo, hi) = tone.shape_luminance();
        (0..n)
            .map(|ix| self.color(ix).with_luminance_in(lo, hi))
            .collect()
    }
}

/// The immersive view's color roles, all tints of the cover: a deep (or, in the light tone,
/// pale) base, text at the other end, the primary pulled until it reads on the base, and a
/// wash for hovers and placeholders.
#[derive(Clone, Copy, Debug)]
pub struct ImmersiveColors {
    pub background: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub wash: Hsla,
    pub tone: Tone,
    base: Rgb,
}

impl ImmersiveColors {
    pub fn derive(palette: &CoverPalette) -> Self {
        let primary = palette.primary();
        let tone = Tone::of(palette);
        let (base, text, accent) = match tone {
            Tone::Dark => (
                primary.mix(Rgb::BLACK, 0.7).with_luminance_in(0.07, 0.11),
                Rgb::WHITE.mix(primary, 0.10).with_luminance_in(0.88, 1.0),
                primary.with_luminance_in(0.55, 0.80),
            ),
            Tone::Light => (
                primary.mix(Rgb::WHITE, 0.7).with_luminance_in(0.86, 0.92),
                Rgb::BLACK.mix(primary, 0.15).with_luminance_in(0.0, 0.12),
                primary.with_luminance_in(0.25, 0.45),
            ),
        };
        Self {
            background: hsla(base),
            text: hsla(text),
            text_muted: hsla(text.mix(base, 0.38)),
            accent: hsla(accent),
            wash: hsla(text.mix(base, 0.85)),
            tone,
            base,
        }
    }
}

/// Replicated edge texels around the picture; see [`raster::Raster::into_render_image`].
const BLEED_GUARD: usize = 2;
/// Pictures painted around one loop of the motion. Soft modes crossfade cleanly at 64; the
/// nebula's sharp streaks step between pictures that far apart, so it gets twice as many.
const KEYFRAMES: usize = 128;

fn keyframes(mode: BackdropMode) -> usize {
    match mode {
        BackdropMode::Nebula => 2 * KEYFRAMES,
        _ => KEYFRAMES,
    }
}
/// One trip around the loop.
pub const LOOP: Duration = Duration::from_secs(30);
/// How often the view repaints while the backdrop moves: 20 frames a second is plenty for a
/// drift this slow and soft, and every frame re-renders the whole window.
pub const FRAME: Duration = Duration::from_millis(50);

pub struct Backdrop {
    pub colors: ImmersiveColors,
    /// The pictures plus their guard borders, in loop order: paint them at
    /// [`Backdrop::image_bounds`]. One frame while the full set is still building.
    frames: Vec<Arc<RenderImage>>,
}

impl Backdrop {
    /// The two keyframes around `phase` (in `0..1`) and how far the picture is from the first
    /// toward the second: paint the first, then the second at that opacity, unless it is 0.
    pub fn frame(&self, phase: f32) -> (Arc<RenderImage>, Arc<RenderImage>, f32) {
        let n = self.frames.len();
        let at = phase.rem_euclid(1.0) * n as f32;
        let ix = at as usize % n;
        let next = (ix + 1) % n;
        let blend = if next == ix { 0.0 } else { at - at.floor() };
        (self.frames[ix].clone(), self.frames[next].clone(), blend)
    }

    /// Where to paint a whole texture so that its picture, minus the guard, exactly fills
    /// `bounds`: each guard texel lands one stretched texel outside.
    pub fn image_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let texels = self.frames[0].size(0);
        let guard = BLEED_GUARD as f32;
        let picture_w = u32::from(texels.width) as f32 - 2.0 * guard;
        let picture_h = u32::from(texels.height) as f32 - 2.0 * guard;
        let (sx, sy) = (
            bounds.size.width / picture_w,
            bounds.size.height / picture_h,
        );
        Bounds {
            origin: point(bounds.origin.x - sx * guard, bounds.origin.y - sy * guard),
            size: size(
                sx * (picture_w + 2.0 * guard),
                sy * (picture_h + 2.0 * guard),
            ),
        }
    }
}

/// The keyframes of one backdrop, ready to paint anywhere but the UI thread; [`Build::run`]
/// spreads them over the machine's cores. Pure data, so it can cross to a background task.
/// It stops between keyframes once the cache has moved on to another generation.
pub struct Build {
    generation: u64,
    live: Arc<AtomicU64>,
    mode: BackdropMode,
    palette: CoverPalette,
    colors: ImmersiveColors,
    first: Option<Arc<RenderImage>>,
}

/// What a [`Build`] produced, for [`BackdropCache::install`].
pub struct Built {
    generation: u64,
    stage: Stage,
    frames: Vec<Arc<RenderImage>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Still,
    Full,
}

impl Build {
    fn keyframe(&self, k: usize) -> Arc<RenderImage> {
        let phase = k as f32 / keyframes(self.mode) as f32;
        painter(self.mode)(&self.palette, self.colors.base, self.colors.tone, phase)
            .into_render_image(BLEED_GUARD)
    }

    fn superseded(&self) -> bool {
        self.live.load(Ordering::Relaxed) != self.generation
    }

    /// Keyframe 0 alone, to show while [`Build::run`] paints the rest; `run` reuses it. `None`
    /// once superseded.
    pub fn still(&mut self) -> Option<Built> {
        if self.superseded() {
            return None;
        }
        let first = self.keyframe(0);
        self.first = Some(first.clone());
        Some(Built {
            generation: self.generation,
            stage: Stage::Still,
            frames: vec![first],
        })
    }

    /// The whole loop, or `None` once superseded.
    pub fn run(self) -> Option<Built> {
        let frames = self.paint_loop(|k| match &self.first {
            Some(first) if k == 0 => first.clone(),
            _ => self.keyframe(k),
        })?;
        Some(Built {
            generation: self.generation,
            stage: Stage::Full,
            frames,
        })
    }

    /// Every keyframe from `paint`, the workers taking the next unpainted one in turn so fast
    /// and slow cores finish together, each checking for supersession before it starts one.
    fn paint_loop(
        &self,
        paint: impl Fn(usize) -> Arc<RenderImage> + Sync,
    ) -> Option<Vec<Arc<RenderImage>>> {
        let count = keyframes(self.mode);
        let next = AtomicUsize::new(0);
        let slots: Vec<OnceLock<Arc<RenderImage>>> = (0..count).map(|_| OnceLock::new()).collect();
        std::thread::scope(|scope| {
            for _ in 0..build_threads().min(count) {
                scope.spawn(|| {
                    while !self.superseded() {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(slot) = slots.get(k) else { break };
                        slot.set(paint(k)).ok();
                    }
                });
            }
        });
        if self.superseded() {
            return None;
        }
        slots.into_iter().map(OnceLock::into_inner).collect()
    }
}

/// Every core but one: the UI thread and the audio decoder each need a core to stay smooth,
/// and they mostly idle, so one spare core covers both.
fn build_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1))
}

/// The last backdrop, what it was built from, the loop clock, the build waiting for a thread,
/// and the textures replaced backdrops left in the atlas.
pub struct BackdropCache {
    current: Option<Current>,
    generation: Arc<AtomicU64>,
    pending: Option<Build>,
    started: Instant,
    retired: Vec<Arc<RenderImage>>,
}

impl Default for BackdropCache {
    fn default() -> Self {
        Self {
            current: None,
            generation: Arc::default(),
            pending: None,
            started: Instant::now(),
            retired: Vec::new(),
        }
    }
}

struct Current {
    mode: BackdropMode,
    source: Source,
    shown: Shown,
}

/// How far the pictures for the current source have come.
enum Shown {
    /// None painted yet: the previous source's pictures when they share the tone, else a flat
    /// base, under the new source's colors.
    Placeholder(Arc<Backdrop>),
    /// Keyframe 0 alone, while the rest of the loop paints.
    Still(Arc<Backdrop>),
    Full(Arc<Backdrop>),
}

impl Shown {
    fn backdrop(&self) -> &Arc<Backdrop> {
        match self {
            Shown::Placeholder(backdrop) | Shown::Still(backdrop) | Shown::Full(backdrop) => {
                backdrop
            }
        }
    }
}

enum Source {
    Cover(SharedArtwork),
    Theme(CoverPalette),
}

impl Source {
    fn same(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::Cover(a), Source::Cover(b)) => Arc::ptr_eq(a, b),
            (Source::Theme(a), Source::Theme(b)) => a == b,
            _ => false,
        }
    }

    fn palette(&self) -> CoverPalette {
        match self {
            Source::Cover(art) => {
                CoverPalette::from_pixels(art.width, art.height, &art.pixels).with_variety()
            }
            Source::Theme(palette) => palette.clone().with_variety(),
        }
    }
}

impl BackdropCache {
    /// The backdrop for `cover`, or for `fallback` when there is none (local files often have
    /// no art; see [`theme_palette`]), rebuilt only when either or the mode changes. A rebuild
    /// returns a placeholder in the new colors at once and leaves the pictures to paint in
    /// [`BackdropCache::take_build`].
    pub fn get(
        &mut self,
        mode: BackdropMode,
        cover: Option<&SharedArtwork>,
        fallback: &CoverPalette,
    ) -> Arc<Backdrop> {
        let source = match cover {
            Some(art) => Source::Cover(art.clone()),
            None => Source::Theme(fallback.clone()),
        };
        if let Some(current) = &self.current
            && current.mode == mode
            && current.source.same(&source)
        {
            return current.shown.backdrop().clone();
        }
        let palette = source.palette();
        let colors = ImmersiveColors::derive(&palette);
        let frames = match self.current.take() {
            Some(previous) if previous.shown.backdrop().colors.tone == colors.tone => {
                previous.shown.backdrop().frames.clone()
            }
            previous => {
                if let Some(previous) = previous {
                    self.retired
                        .extend(previous.shown.backdrop().frames.iter().cloned());
                }
                vec![raster::Raster::new(1, 1, colors.base).into_render_image(BLEED_GUARD)]
            }
        };
        self.pending = Some(Build {
            generation: self.generation.fetch_add(1, Ordering::Relaxed) + 1,
            live: self.generation.clone(),
            mode,
            palette,
            colors,
            first: None,
        });
        let placeholder = Arc::new(Backdrop { colors, frames });
        self.current = Some(Current {
            mode,
            source,
            shown: Shown::Placeholder(placeholder.clone()),
        });
        placeholder
    }

    /// The build the last [`BackdropCache::get`] left behind, if any: run it off the UI
    /// thread and hand the result to [`BackdropCache::install`].
    pub fn take_build(&mut self) -> Option<Build> {
        self.pending.take()
    }

    /// Swaps a build's frames in, unless the cover or mode has moved on since.
    pub fn install(&mut self, built: Built) {
        let Some(current) = self.current.as_mut() else {
            return;
        };
        if built.generation != self.generation.load(Ordering::Relaxed)
            || (built.stage == Stage::Still && matches!(current.shown, Shown::Full(_)))
        {
            return;
        }
        let replaced = current.shown.backdrop();
        self.retired.extend(
            replaced
                .frames
                .iter()
                .filter(|old| !built.frames.iter().any(|new| Arc::ptr_eq(old, new)))
                .cloned(),
        );
        let backdrop = Arc::new(Backdrop {
            colors: replaced.colors,
            frames: built.frames,
        });
        current.shown = match built.stage {
            Stage::Still => Shown::Still(backdrop),
            Stage::Full => Shown::Full(backdrop),
        };
    }

    /// Lets go of every picture, for when the view closes: the next [`BackdropCache::get`]
    /// starts over from a placeholder, and builds still running stop and are not installed.
    /// The palette is not worth keeping: extracting it again takes well under a millisecond.
    pub fn suspend(&mut self) {
        if let Some(current) = self.current.take() {
            self.retired
                .extend(current.shown.backdrop().frames.iter().cloned());
            self.generation.fetch_add(1, Ordering::Relaxed);
            self.pending = None;
        }
    }

    /// Where the loop is right now, in `0..1`; the clock runs from the cache's creation so
    /// toggling the view never restarts the motion.
    pub fn phase(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() / LOOP.as_secs_f32()).fract()
    }

    /// Hands every texture a rebuild has replaced to `drop`, which should remove it from the
    /// window's atlas.
    pub fn release(&mut self, drop: impl FnMut(Arc<RenderImage>)) {
        self.retired.drain(..).for_each(drop);
    }
}

/// The theme's accents as a palette, so a track without art still gets a backdrop in the
/// theme's own hues.
pub fn theme_palette(theme: &ResolvedTheme) -> CoverPalette {
    CoverPalette::from_colors(
        [&theme.primary, &theme.secondary, &theme.highlight_bg]
            .into_iter()
            .map(|color| rgb(color.gpui(WINDOW_FG())))
            .collect(),
    )
}

fn rgb(color: Hsla) -> Rgb {
    let c = Rgba::from(color);
    Rgb::new(c.r, c.g, c.b)
}

fn hsla(color: Rgb) -> Hsla {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: 1.0,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(color: Hsla) -> f32 {
        rgb(color).luminance()
    }

    fn full(mode: BackdropMode, palette: &CoverPalette) -> Backdrop {
        let colors = ImmersiveColors::derive(palette);
        let built = Build {
            generation: 0,
            mode,
            palette: palette.clone(),
            colors,
            first: None,
            live: Arc::default(),
        }
        .run()
        .unwrap();
        Backdrop {
            colors,
            frames: built.frames,
        }
    }

    fn white_backdrop() -> Backdrop {
        full(
            BackdropMode::Lights,
            &CoverPalette::from_colors(vec![Rgb::WHITE]),
        )
    }

    #[test]
    fn roles_keep_text_readable_on_the_base() {
        for primary in [
            Rgb::WHITE,
            Rgb::BLACK,
            Rgb::from_u8(30, 60, 230),
            Rgb::from_u8(250, 240, 200),
        ] {
            let colors = ImmersiveColors::derive(&CoverPalette::from_colors(vec![primary]));
            let (bg, text, accent) = (lum(colors.background), lum(colors.text), lum(colors.accent));
            match colors.tone {
                Tone::Dark => assert!(
                    bg <= 0.111 && text >= 0.879 && accent >= 0.549,
                    "{primary:?}"
                ),
                Tone::Light => assert!(
                    bg >= 0.859 && text <= 0.121 && accent <= 0.451,
                    "{primary:?}"
                ),
            }
            let (muted, wash) = (
                (lum(colors.text_muted) - bg).abs(),
                (lum(colors.wash) - bg).abs(),
            );
            assert!(muted < (text - bg).abs() && muted > wash, "{primary:?}");
        }
    }

    #[test]
    fn light_covers_get_the_light_tone() {
        assert_eq!(
            Tone::of(&CoverPalette::from_colors(vec![Rgb::from_u8(
                250, 240, 200
            )])),
            Tone::Light
        );
        assert_eq!(
            Tone::of(&CoverPalette::from_colors(vec![Rgb::from_u8(30, 60, 230)])),
            Tone::Dark
        );
    }

    #[test]
    fn every_mode_loops_moves_and_keeps_its_tone() {
        let palettes = [
            CoverPalette::from_colors(vec![Rgb::from_u8(30, 60, 230), Rgb::from_u8(220, 40, 90)]),
            CoverPalette::from_colors(vec![
                Rgb::from_u8(250, 240, 200),
                Rgb::from_u8(120, 200, 230),
            ]),
        ];
        for mode in BackdropMode::ALL {
            for palette in &palettes {
                let palette = palette.clone().with_variety();
                let colors = ImmersiveColors::derive(&palette);
                let paint = |phase| painter(mode)(&palette, colors.base, colors.tone, phase);
                let (start, end, later) = (paint(0.0), paint(1.0), paint(0.3));
                let seam = start
                    .pixels()
                    .iter()
                    .zip(end.pixels())
                    .map(|(a, b)| (a.luminance() - b.luminance()).abs());
                assert!(seam.fold(0.0f32, f32::max) < 1e-3, "{mode:?} seams");
                let motion = start
                    .pixels()
                    .iter()
                    .zip(later.pixels())
                    .map(|(a, b)| (a.luminance() - b.luminance()).abs());
                assert!(motion.fold(0.0f32, f32::max) > 0.02, "{mode:?} is still");
                let (lo, hi) = colors.tone.shape_luminance();
                let base = colors.base.luminance();
                for pixel in start.pixels() {
                    let lum = pixel.luminance();
                    match colors.tone {
                        Tone::Dark => {
                            assert!(lum <= hi + 0.01 && lum >= base - 0.01, "{mode:?} {lum}")
                        }
                        Tone::Light => {
                            assert!(lum >= lo - 0.01 && lum <= base + 0.01, "{mode:?} {lum}")
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn image_bounds_put_the_guard_just_outside() {
        let backdrop = white_backdrop();
        let texels = u32::from(backdrop.frames[0].size(0).width) as f32;
        let picture = texels - 2.0 * BLEED_GUARD as f32;
        let bounds = Bounds {
            origin: point(gpui::px(10.0), gpui::px(20.0)),
            size: size(gpui::px(picture * 10.0), gpui::px(picture * 5.0)),
        };
        let image = backdrop.image_bounds(bounds);
        assert_eq!(
            image.origin,
            point(gpui::px(10.0 - 20.0), gpui::px(20.0 - 10.0))
        );
        assert_eq!(
            image.size,
            size(gpui::px(texels * 10.0), gpui::px(texels * 5.0))
        );
    }

    #[test]
    fn frames_crossfade_neighbours_and_wrap() {
        let backdrop = white_backdrop();
        assert_eq!(backdrop.frames.len(), KEYFRAMES);
        let (a, b, t) = backdrop.frame(0.0);
        assert!(
            Arc::ptr_eq(&a, &backdrop.frames[0])
                && Arc::ptr_eq(&b, &backdrop.frames[1])
                && t == 0.0
        );
        let (a, b, t) = backdrop.frame(1.5 / KEYFRAMES as f32);
        assert!(Arc::ptr_eq(&a, &backdrop.frames[1]) && Arc::ptr_eq(&b, &backdrop.frames[2]));
        assert!((t - 0.5).abs() < 1e-4);
        let (a, b, t) = backdrop.frame((KEYFRAMES as f32 - 0.5) / KEYFRAMES as f32);
        assert!(
            Arc::ptr_eq(&a, &backdrop.frames[KEYFRAMES - 1])
                && Arc::ptr_eq(&b, &backdrop.frames[0])
        );
        assert!((t - 0.5).abs() < 1e-4);
        let (a, _, _) = backdrop.frame(1.0);
        assert!(Arc::ptr_eq(&a, &backdrop.frames[0]));
    }

    #[test]
    fn a_stub_never_blends() {
        let stub = Backdrop {
            colors: white_backdrop().colors,
            frames: vec![white_backdrop().frames[0].clone()],
        };
        let (a, b, t) = stub.frame(0.7);
        assert!(Arc::ptr_eq(&a, &b) && t == 0.0);
    }

    fn art(r: u8, g: u8, b: u8) -> SharedArtwork {
        Arc::new(echo_core::artwork::Artwork {
            width: 1,
            height: 1,
            pixels: vec![r, g, b, 255],
        })
    }

    fn released(cache: &mut BackdropCache) -> usize {
        let mut count = 0;
        cache.release(|_| count += 1);
        count
    }

    fn is_flat(backdrop: &Backdrop) -> bool {
        let texels = 1 + 2 * BLEED_GUARD as u32;
        backdrop.frames.len() == 1 && u32::from(backdrop.frames[0].size(0).width) == texels
    }

    #[test]
    fn cache_shows_a_placeholder_then_the_still_then_the_loop_and_ignores_stale_builds() {
        let theme = CoverPalette::from_colors(vec![Rgb::from_u8(0, 200, 200)]);
        let (a, b) = (art(200, 0, 0), art(20, 20, 120));
        let mut cache = BackdropCache::default();
        let placeholder = cache.get(BackdropMode::Lights, Some(&a), &theme);
        assert!(is_flat(&placeholder));
        let mut build = cache.take_build().expect("a miss leaves a build");
        assert!(cache.take_build().is_none());
        assert!(Arc::ptr_eq(
            &placeholder,
            &cache.get(BackdropMode::Lights, Some(&a), &theme)
        ));
        assert_eq!(released(&mut cache), 0);

        cache.install(build.still().unwrap());
        let still = cache.get(BackdropMode::Lights, Some(&a), &theme);
        assert!(still.frames.len() == 1 && !is_flat(&still));
        assert_eq!(released(&mut cache), 1);
        cache.install(build.run().unwrap());
        let full = cache.get(BackdropMode::Lights, Some(&a), &theme);
        assert_eq!(full.frames.len(), KEYFRAMES);
        assert!(Arc::ptr_eq(&full.frames[0], &still.frames[0]));
        assert_eq!(
            released(&mut cache),
            0,
            "the still is the loop's first frame"
        );

        let second = cache.get(BackdropMode::Lights, Some(&b), &theme);
        assert!(Arc::ptr_eq(&second.frames[0], &full.frames[0]));
        assert_eq!(second.frames.len(), KEYFRAMES);
        assert_ne!(second.colors.background, full.colors.background);
        let mut stale = cache.take_build().unwrap();
        let finished_before_superseded = stale.still().unwrap();
        let third = cache.get(BackdropMode::Mesh, Some(&b), &theme);
        assert!(Arc::ptr_eq(&third.frames[0], &full.frames[0]));
        let mut current = cache.take_build().unwrap();
        assert_eq!(
            released(&mut cache),
            0,
            "placeholders keep the shown pictures"
        );
        assert!(stale.run().is_none());
        cache.install(finished_before_superseded);
        assert!(Arc::ptr_eq(
            &third,
            &cache.get(BackdropMode::Mesh, Some(&b), &theme)
        ));
        let still = current.still().unwrap();
        cache.install(current.run().unwrap());
        cache.install(still);
        let installed = cache.get(BackdropMode::Mesh, Some(&b), &theme);
        assert_eq!(installed.frames.len(), keyframes(BackdropMode::Mesh));
        assert_eq!(released(&mut cache), KEYFRAMES);

        let fallback = cache.get(BackdropMode::Mesh, None, &theme);
        assert!(Arc::ptr_eq(
            &fallback,
            &cache.get(BackdropMode::Mesh, None, &theme)
        ));
    }

    #[test]
    fn a_superseded_build_stops_between_keyframes() {
        let theme = CoverPalette::from_colors(vec![Rgb::from_u8(0, 200, 200)]);
        let mut cache = BackdropCache::default();
        cache.get(BackdropMode::Nebula, Some(&art(20, 20, 120)), &theme);
        let mut build = cache.take_build().unwrap();
        cache.get(BackdropMode::Nebula, Some(&art(120, 20, 20)), &theme);
        assert!(build.still().is_none());

        let build = cache.take_build().unwrap();
        let blank = || raster::Raster::new(1, 1, Rgb::BLACK).into_render_image(0);
        let painted = AtomicUsize::new(0);
        let live = cache.generation.clone();
        let frames = build.paint_loop(|_| {
            if painted.fetch_add(1, Ordering::Relaxed) == 3 {
                live.fetch_add(1, Ordering::Relaxed);
            }
            blank()
        });
        assert!(frames.is_none());
        let painted = painted.into_inner();
        assert!(
            painted <= 4 + build_threads(),
            "{painted} of {} keyframes",
            keyframes(BackdropMode::Nebula)
        );
        assert!(build.run().is_none());
    }

    #[test]
    fn suspending_releases_every_picture_and_stops_the_build() {
        let theme = CoverPalette::from_colors(vec![Rgb::from_u8(0, 200, 200)]);
        let cover = art(20, 20, 120);
        let mut cache = BackdropCache::default();
        cache.get(BackdropMode::Mesh, Some(&cover), &theme);
        let mut build = cache.take_build().unwrap();
        cache.install(build.still().unwrap());
        cache.install(build.run().unwrap());
        released(&mut cache);
        let mut running = {
            cache.get(BackdropMode::Lights, Some(&cover), &theme);
            cache.take_build().unwrap()
        };
        let early = running.still().unwrap();

        cache.suspend();
        assert_eq!(released(&mut cache), keyframes(BackdropMode::Mesh));
        assert!(running.run().is_none());
        cache.install(early);
        cache.suspend();
        assert_eq!(released(&mut cache), 0, "nothing installs while suspended");

        let reopened = cache.get(BackdropMode::Lights, Some(&cover), &theme);
        assert!(is_flat(&reopened));
        assert!(cache.take_build().is_some());
    }

    #[test]
    fn a_change_of_tone_drops_the_previous_pictures_for_a_flat_base() {
        let theme = CoverPalette::from_colors(vec![Rgb::from_u8(0, 200, 200)]);
        let mut cache = BackdropCache::default();
        cache.get(BackdropMode::Mesh, Some(&art(20, 20, 120)), &theme);
        let mut build = cache.take_build().unwrap();
        cache.install(build.still().unwrap());
        cache.install(build.run().unwrap());
        released(&mut cache);
        let light = cache.get(BackdropMode::Mesh, Some(&art(250, 240, 200)), &theme);
        assert_eq!(light.colors.tone, Tone::Light);
        assert!(is_flat(&light));
        let base = light.colors.base;
        let texel = &light.frames[0].as_bytes(0).unwrap()[..3];
        assert_eq!(
            texel,
            [base.b, base.g, base.r].map(|v| (v * 255.0).round() as u8)
        );
        assert_eq!(released(&mut cache), keyframes(BackdropMode::Mesh));
    }

    #[test]
    fn the_nebula_gets_more_keyframes_than_the_soft_modes() {
        assert!(keyframes(BackdropMode::Nebula) >= keyframes(BackdropMode::Lights) * 3 / 2);
        assert!(
            BackdropMode::ALL
                .iter()
                .all(|mode| keyframes(*mode) >= KEYFRAMES)
        );
    }

    #[test]
    fn the_clock_wraps_within_the_loop() {
        let phase = BackdropCache::default().phase();
        assert!((0.0..1.0).contains(&phase));
    }
}
