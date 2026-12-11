//! The echo app icon: a vinyl record seen face-on on a rounded tile, with two sets of tapered
//! grooves cut into it, one in the upper left and the same set turned half a turn in the lower
//! right, like light catching a spinning record.
//!
//! Everything is derived from three theme colors, so any theme (bundled or user-made) gets an
//! icon without a hand-drawn asset. The record is two-tone against the tile: the disc blends
//! `primary` into `secondary`, and the label and grooves are cut out of it so the tile, built
//! from `background`, shows through. Dark backgrounds give a dark tile with a bright disc;
//! light ones flip to a pale tile with a deeper disc. Either way the disc is pushed away from
//! the tile until the two keep a minimum contrast, so a theme whose accent sits close to its
//! background still gets a readable record.
//!
//! Small renders swap in coarser geometry (fewer, wider grooves, a bigger disc, no spindle
//! hole) so the record and its grooves survive at 16 and 32 px instead of blurring into a dot.
//!
//! [`Canvas::MacOs`] follows the macOS icon grid: a 1024 canvas with an 824 rounded tile
//! centred in it and the drop shadow in the margin. [`Canvas::Square`] fills nearly the whole
//! canvas, which suits Windows, Linux and tray icons that have no such margin.

use std::fmt::Write as _;

/// An sRGB color, 0–255 per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `#rrggbb` (case-insensitive, `#` optional).
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim().trim_start_matches('#');
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self(channel(0)?, channel(2)?, channel(4)?))
    }

    fn channels(self) -> [f64; 3] {
        [self.0, self.1, self.2].map(|c| f64::from(c) / 255.0)
    }

    fn from_channels(c: [f64; 3]) -> Self {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self(byte(c[0]), byte(c[1]), byte(c[2]))
    }

    /// Linear interpolation toward `other` by `t` (0 = self, 1 = other).
    fn mix(self, other: Self, t: f64) -> Self {
        let (a, b) = (self.channels(), other.channels());
        Self::from_channels([0, 1, 2].map(|i| a[i] * (1.0 - t) + b[i] * t))
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        let [r, g, b] = self.channels().map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// WCAG contrast ratio, from 1 (identical) to 21 (black on white).
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);

/// The three theme colors the icon is drawn from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconColors {
    pub primary: Rgb,
    pub secondary: Rgb,
    pub background: Rgb,
}

/// The least contrast the disc keeps against every part of the tile, and so also the label
/// and grooves (cut out of the disc) against the disc around them.
pub const MIN_CONTRAST: f64 = 3.0;

/// The colors the icon is painted in, derived from [`IconColors`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Whether the tile is the pale one, chosen for light theme backgrounds.
    pub light: bool,
    /// The tile's vertical gradient. The label and grooves show the tile through the disc.
    pub tile_top: Rgb,
    pub tile_bottom: Rgb,
    /// The disc's diagonal gradient, from upper left to lower right.
    pub disc_start: Rgb,
    pub disc_end: Rgb,
}

impl Palette {
    pub fn new(colors: IconColors) -> Self {
        let IconColors {
            primary,
            secondary,
            background,
        } = colors;
        let light = background.luminance() > 0.4;
        let (tile_top, tile_bottom, disc_start, disc_end, away) = if light {
            (
                background.mix(WHITE, 0.55),
                background.mix(primary, 0.06),
                primary.mix(BLACK, 0.12),
                secondary.mix(BLACK, 0.2),
                BLACK,
            )
        } else {
            (
                background.mix(primary, 0.12).mix(WHITE, 0.04),
                background.mix(BLACK, 0.35),
                primary,
                secondary,
                WHITE,
            )
        };
        let tile = [tile_top, tile_bottom];
        Self {
            light,
            tile_top,
            tile_bottom,
            disc_start: contrasting(disc_start, &tile, away),
            disc_end: contrasting(disc_end, &tile, away),
        }
    }

    /// The lowest contrast between any disc color and any tile color.
    pub fn min_contrast(&self) -> f64 {
        [self.disc_start, self.disc_end]
            .into_iter()
            .flat_map(|disc| [self.tile_top, self.tile_bottom].map(|tile| disc.contrast(tile)))
            .fold(f64::INFINITY, f64::min)
    }
}

/// `color` moved toward `away` in small steps until it keeps [`MIN_CONTRAST`] against every
/// color in `against`.
fn contrasting(color: Rgb, against: &[Rgb], away: Rgb) -> Rgb {
    (0..=50)
        .map(|step| color.mix(away, f64::from(step) / 50.0))
        .find(|c| against.iter().all(|a| c.contrast(*a) >= MIN_CONTRAST))
        .unwrap_or(away)
}

/// Where the tile sits on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Canvas {
    /// The macOS icon grid: an 824 tile in a 1024 canvas, with a drop shadow in the margin.
    MacOs,
    /// A tile filling all but a sliver of the canvas, for icons with no system margin.
    Square,
}

impl Canvas {
    /// The tile's inset from each edge and its corner radius, in 1024 canvas units.
    fn tile(self) -> (f64, f64) {
        match self {
            Self::MacOs => (100.0, 185.0),
            Self::Square => (24.0, 220.0),
        }
    }
}

/// One groove of the upper-left set: an arc around the disc's centre, tapering to points at
/// both ends. The lower-right set is the same arcs turned half a turn. Radii and widths are
/// fractions of the disc radius; angles are degrees clockwise from 3 o'clock.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Groove {
    radius: f64,
    width: f64,
    from: f64,
    to: f64,
}

/// A groove centred on the upper-left diagonal, sweeping `half` degrees either side of it.
const fn groove(radius: f64, width: f64, half: f64) -> Groove {
    Groove {
        radius,
        width,
        from: -135.0 - half,
        to: -135.0 + half,
    }
}

/// How much of the record is drawn, chosen by how many pixels the tile covers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detail {
    /// Disc radius as a fraction of the tile's side.
    disc: f64,
    /// Label radius as a fraction of the disc radius.
    label: f64,
    /// Spindle hole radius as a fraction of the disc radius, if it is drawn at all.
    hole: Option<f64>,
    grooves: &'static [Groove],
    /// How sharply grooves taper: the exponent on the sine that swells their width.
    taper: f64,
    /// Whether the soft shadow under the disc is drawn; it only muddies small renders.
    depth: bool,
}

/// Every detail level, finest first, with the smallest tile size in pixels it is used down to.
const DETAILS: [(f64, Detail); 4] = [
    (
        72.0,
        Detail {
            disc: 0.385,
            label: 0.35,
            hole: Some(0.075),
            grooves: &[
                groove(0.50, 0.060, 30.0),
                groove(0.62, 0.060, 36.0),
                groove(0.74, 0.060, 42.0),
                groove(0.86, 0.060, 48.0),
            ],
            taper: 0.55,
            depth: true,
        },
    ),
    (
        36.0,
        Detail {
            disc: 0.40,
            label: 0.34,
            hole: Some(0.10),
            grooves: &[groove(0.56, 0.11, 34.0), groove(0.80, 0.11, 46.0)],
            taper: 0.45,
            depth: false,
        },
    ),
    (
        20.0,
        Detail {
            disc: 0.44,
            label: 0.30,
            hole: None,
            grooves: &[groove(0.54, 0.16, 36.0), groove(0.81, 0.16, 48.0)],
            taper: 0.3,
            depth: false,
        },
    ),
    (
        0.0,
        Detail {
            disc: 0.46,
            label: 0.30,
            hole: None,
            grooves: &[groove(0.65, 0.26, 48.0)],
            taper: 0.3,
            depth: false,
        },
    ),
];

impl Detail {
    /// The detail level for a render `size` px wide on `canvas`.
    pub fn for_size(canvas: Canvas, size: u32) -> Self {
        let (inset, _) = canvas.tile();
        let tile_px = f64::from(size) * (1024.0 - 2.0 * inset) / 1024.0;
        DETAILS
            .iter()
            .find(|(min, _)| tile_px >= *min)
            .map_or(DETAILS[DETAILS.len() - 1].1, |(_, detail)| *detail)
    }

    /// The finest level, used where the icon is scaled by the system.
    pub fn full() -> Self {
        DETAILS[0].1
    }

    /// Grooves in each of the two sets.
    pub fn groove_count(&self) -> usize {
        self.grooves.len()
    }

    pub fn has_spindle_hole(&self) -> bool {
        self.hole.is_some()
    }
}

/// The record's shapes in 1024 canvas units, centred on the canvas.
struct Record {
    radius: f64,
    label: f64,
    hole: Option<f64>,
    grooves: Vec<String>,
}

const CENTRE: f64 = 512.0;

impl Record {
    fn new(canvas: Canvas, detail: Detail) -> Self {
        let (inset, _) = canvas.tile();
        let radius = (1024.0 - 2.0 * inset) * detail.disc;
        Self {
            radius,
            label: radius * detail.label,
            hole: detail.hole.map(|h| radius * h),
            grooves: [0.0, 180.0]
                .iter()
                .flat_map(|turn| {
                    detail
                        .grooves
                        .iter()
                        .map(move |g| groove_path(radius, *g, *turn, detail.taper))
                })
                .collect(),
        }
    }

    /// The disc with the label and grooves cut out (fill with `evenodd`).
    fn disc_path(&self) -> String {
        let mut d = circle_path(self.radius);
        d.push_str(&circle_path(self.label));
        for groove in &self.grooves {
            d.push_str(groove);
        }
        d
    }
}

/// A full circle around the canvas centre as two arcs.
fn circle_path(r: f64) -> String {
    let (left, right) = (CENTRE - r, CENTRE + r);
    format!(
        "M{left:.1},{CENTRE} A{r:.1},{r:.1} 0 1 0 {right:.1},{CENTRE} A{r:.1},{r:.1} 0 1 0 {left:.1},{CENTRE} Z "
    )
}

/// A groove as a closed sliver: the arc offset outward and back inward by a half-width that
/// swells from nothing at the ends to `width / 2` in the middle, turned by `turn` degrees.
fn groove_path(disc: f64, g: Groove, turn: f64, taper: f64) -> String {
    const STEPS: usize = 48;
    let point = |u: f64, side: f64| {
        let angle = (g.from + (g.to - g.from) * u + turn).to_radians();
        let half = disc * g.width / 2.0 * (std::f64::consts::PI * u).sin().powf(taper);
        let r = disc * g.radius + side * half;
        (CENTRE + r * angle.cos(), CENTRE + r * angle.sin())
    };
    let outer = (0..=STEPS).map(|i| point(i as f64 / STEPS as f64, 1.0));
    let inner = (1..STEPS)
        .rev()
        .map(|i| point(i as f64 / STEPS as f64, -1.0));
    let mut d = String::with_capacity(STEPS * 2 * 14);
    for (i, (x, y)) in outer.chain(inner).enumerate() {
        let _ = write!(d, "{}{x:.1},{y:.1} ", if i == 0 { "M" } else { "L" });
    }
    d.push_str("Z ");
    d
}

/// The tile: a square inset from each edge with rounded corners, close to Apple's
/// continuous-corner template.
fn tile_path(canvas: Canvas) -> String {
    let (a, r) = canvas.tile();
    let b = 1024.0 - a;
    let (near, far) = (a + r, b - r);
    let k = r * 0.45;
    let (kn, kf) = (a + k, b - k);
    format!(
        "M{near},{a} H{far} C{kf},{a} {b},{kn} {b},{near} V{far} C{b},{kf} {kf},{b} {far},{b} \
         H{near} C{kn},{b} {a},{kf} {a},{far} V{near} C{a},{kn} {kn},{a} {near},{a} Z"
    )
}

/// The icon as a standalone 1024×1024 SVG document.
pub fn svg(colors: IconColors, canvas: Canvas, detail: Detail) -> String {
    let palette = Palette::new(colors);
    let record = Record::new(canvas, detail);
    let tile = tile_path(canvas);
    let disc = record.disc_path();
    let (tile_top, tile_bottom) = (palette.tile_top.hex(), palette.tile_bottom.hex());
    let (disc_start, disc_end) = (palette.disc_start.hex(), palette.disc_end.hex());
    let spindle = record.hole.map_or(String::new(), |r| {
        format!(
            r#"<path d="{}" fill="url(#disc)"/>"#,
            circle_path(r).trim_end()
        )
    });
    let tile_shadow = match canvas {
        Canvas::MacOs => r#" filter="url(#shadow)""#,
        Canvas::Square => "",
    };
    let outline = circle_path(record.radius);
    let outline = outline.trim_end();
    let (depth, edge) = if detail.depth {
        (
            format!(
                r##"<g clip-path="url(#outside)"><path d="{outline}" fill="#000" fill-opacity="{}" filter="url(#depth)" transform="translate(0 10)"/></g>
"##,
                if palette.light { 0.22 } else { 0.4 }
            ),
            format!(
                r#"<path d="{}" fill="none" stroke="url(#edge)" stroke-width="6"/>
"#,
                circle_path(record.radius - 3.0).trim_end()
            ),
        )
    } else {
        (String::new(), String::new())
    };
    let (sheen, rim, edge_opacity) = if palette.light {
        (0.35, 0.8, 0.3)
    } else {
        (0.12, 0.35, 0.35)
    };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
<defs>
<linearGradient id="tile" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{tile_top}"/><stop offset="1" stop-color="{tile_bottom}"/></linearGradient>
<linearGradient id="disc" gradientUnits="userSpaceOnUse" x1="{d0:.1}" y1="{d0:.1}" x2="{d1:.1}" y2="{d1:.1}"><stop offset="0" stop-color="{disc_start}"/><stop offset="1" stop-color="{disc_end}"/></linearGradient>
<linearGradient id="sheen" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="{sheen}"/><stop offset=".5" stop-color="#fff" stop-opacity="0"/></linearGradient>
<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="{rim}"/><stop offset=".5" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity="{rim_bottom}"/></linearGradient>
<clipPath id="clip"><path d="{tile}"/></clipPath>
<clipPath id="outside"><path d="M0,0 H1024 V1024 H0 Z {outline}" clip-rule="evenodd"/></clipPath>
<linearGradient id="edge" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="{edge_opacity}"/><stop offset=".45" stop-color="#fff" stop-opacity="0"/></linearGradient>
<filter id="shadow" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="10" stdDeviation="12" flood-opacity=".3"/></filter>
<filter id="depth" x="-10%" y="-10%" width="120%" height="120%"><feGaussianBlur stdDeviation="14"/></filter>
</defs>
<path d="{tile}" fill="url(#tile)"{tile_shadow}/>
<g clip-path="url(#clip)">
<path d="{tile}" fill="url(#sheen)"/>
{depth}<path d="{disc}" fill="url(#disc)" fill-rule="evenodd"/>
{edge}{spindle}
</g>
<path d="{tile}" fill="none" stroke="url(#rim)" stroke-width="4"/>
</svg>"##,
        disc = disc.trim_end(),
        d0 = CENTRE - record.radius,
        d1 = CENTRE + record.radius,
        rim_bottom = rim / 3.0,
    )
}

/// Renders the icon on `canvas` to a `size`×`size` PNG, with the detail level that suits
/// `size`.
pub fn render_png(colors: IconColors, canvas: Canvas, size: u32) -> Result<Vec<u8>, String> {
    let svg = svg(colors, canvas, Detail::for_size(canvas, size));
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default())
        .map_err(|e| format!("icon SVG did not parse: {e}"))?;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size, size).ok_or("icon size must be non-zero")?;
    let scale = size as f32 / 1024.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| format!("icon PNG did not encode: {e}"))
}

/// Renders the macOS icon at every size an `.icns` holds, each with its own detail level, and
/// packs them into one.
pub fn render_icns(colors: IconColors) -> Result<Vec<u8>, String> {
    let png = |size| render_png(colors, Canvas::MacOs, size);
    let [p16, p32, p64, p128, p256, p512, p1024] = [16, 32, 64, 128, 256, 512, 1024].map(png);
    let (p16, p32, p64, p128, p256, p512, p1024) = (p16?, p32?, p64?, p128?, p256?, p512?, p1024?);
    Ok(icns(&[
        (b"icp4", &p16),
        (b"icp5", &p32),
        (b"ic07", &p128),
        (b"ic08", &p256),
        (b"ic09", &p512),
        (b"ic10", &p1024),
        (b"ic11", &p32),
        (b"ic12", &p64),
        (b"ic13", &p256),
        (b"ic14", &p512),
    ]))
}

/// Packs PNGs into an `.icns`. Each entry is `(OSType, png)`; every modern type code accepts
/// PNG data, which is what `iconutil` writes too.
pub fn icns(entries: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let total: usize = 8 + entries.iter().map(|(_, png)| 8 + png.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(total as u32).to_be_bytes());
    for (kind, png) in entries {
        out.extend_from_slice(*kind);
        out.extend_from_slice(&((8 + png.len()) as u32).to_be_bytes());
        out.extend_from_slice(png);
    }
    out
}

/// Packs square PNGs into an `.ico` (PNG-compressed entries, supported since Windows Vista).
/// Each entry is `(size, png)`; 256 is stored as 0 per the format.
pub fn ico(entries: &[(u32, &[u8])]) -> Vec<u8> {
    let header = 6 + 16 * entries.len();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = header;
    for (size, png) in entries {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in entries {
        out.extend_from_slice(png);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ECHO: IconColors = IconColors {
        primary: Rgb(0x2c, 0xab, 0xf5),
        secondary: Rgb(0x57, 0xe4, 0xe9),
        background: Rgb(0x20, 0x21, 0x30),
    };

    const CHIME: IconColors = IconColors {
        primary: Rgb(0x15, 0x83, 0xcc),
        secondary: Rgb(0x1a, 0xa3, 0xad),
        background: Rgb(0xe6, 0xe9, 0xf4),
    };

    /// Every theme under `themes/`, as `(file name, colors)`.
    fn bundled_themes() -> Vec<(String, IconColors)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        let mut themes: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .map(|path| {
                let text = std::fs::read_to_string(&path).unwrap();
                let color = |key: &str| {
                    text.lines()
                        .filter_map(|line| line.split_once('='))
                        .find(|(k, _)| k.trim() == key)
                        .and_then(|(_, v)| Rgb::from_hex(v.split('#').nth(1)?.get(..6)?))
                        .unwrap_or_else(|| panic!("{} has no `{key}`", path.display()))
                };
                let colors = IconColors {
                    primary: color("primary"),
                    secondary: color("secondary"),
                    background: color("background"),
                };
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    colors,
                )
            })
            .collect();
        themes.sort_by(|a, b| a.0.cmp(&b.0));
        themes
    }

    #[test]
    fn parses_hex() {
        assert_eq!(Rgb::from_hex("#2cabf5"), Some(Rgb(0x2c, 0xab, 0xf5)));
        assert_eq!(Rgb::from_hex("A7C080"), Some(Rgb(0xa7, 0xc0, 0x80)));
        assert_eq!(Rgb::from_hex("#abc"), None);
        assert_eq!(Rgb::from_hex("#zzzzzz"), None);
    }

    #[test]
    fn contrast_matches_wcag() {
        assert!((BLACK.contrast(WHITE) - 21.0).abs() < 1e-9);
        assert!((ECHO.primary.contrast(ECHO.primary) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn renders_a_png_of_the_requested_size() {
        for canvas in [Canvas::MacOs, Canvas::Square] {
            let png = render_png(ECHO, canvas, 64).unwrap();
            assert_eq!(&png[1..4], b"PNG");
            // IHDR width and height, big-endian, right after the 8-byte signature + chunk header.
            assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 64);
            assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 64);
        }
    }

    #[test]
    fn output_is_byte_stable() {
        let detail = Detail::full();
        assert_eq!(
            svg(ECHO, Canvas::MacOs, detail),
            svg(ECHO, Canvas::MacOs, detail)
        );
        assert_eq!(
            render_png(CHIME, Canvas::Square, 32).unwrap(),
            render_png(CHIME, Canvas::Square, 32).unwrap()
        );
    }

    #[test]
    fn light_backgrounds_flip_to_a_pale_tile_and_a_deeper_disc() {
        let dark = Palette::new(ECHO);
        assert!(!dark.light);
        assert!(dark.disc_start.luminance() > dark.tile_top.luminance());

        let light = Palette::new(CHIME);
        assert!(light.light);
        assert!(light.disc_start.luminance() < light.tile_bottom.luminance());
        assert!(light.tile_top.luminance() > CHIME.background.luminance());
    }

    /// The label and grooves are the tile showing through the disc, so this also covers them
    /// against the disc around them.
    #[test]
    fn every_bundled_theme_keeps_the_disc_apart_from_the_tile() {
        let themes = bundled_themes();
        assert!(themes.len() >= 15, "found only {} themes", themes.len());
        for (name, colors) in themes {
            let palette = Palette::new(colors);
            assert!(
                palette.min_contrast() >= MIN_CONTRAST,
                "{name}: disc/tile contrast {:.2}",
                palette.min_contrast()
            );
        }
    }

    #[test]
    fn an_accent_matching_the_background_is_pushed_apart() {
        for background in [
            Rgb(0x30, 0x30, 0x30),
            Rgb(0xd0, 0xd0, 0xd0),
            Rgb(0x80, 0x80, 0x80),
        ] {
            let palette = Palette::new(IconColors {
                primary: background,
                secondary: background,
                background,
            });
            assert!(palette.min_contrast() >= MIN_CONTRAST, "{background:?}");
        }
    }

    #[test]
    fn small_renders_use_fewer_wider_grooves() {
        let full = Detail::for_size(Canvas::MacOs, 1024);
        assert_eq!(full, Detail::full());
        assert_eq!(full.groove_count(), 4);
        assert!(full.has_spindle_hole());

        let at = |size| Detail::for_size(Canvas::MacOs, size);
        assert_eq!(at(64).groove_count(), 2);
        assert_eq!(at(32).groove_count(), 2);
        assert!(!at(32).has_spindle_hole());
        assert_eq!(at(16).groove_count(), 1);
        assert_eq!(Detail::for_size(Canvas::Square, 16).groove_count(), 1);

        let widest = |d: Detail| d.grooves.iter().map(|g| g.width).fold(0.0, f64::max);
        assert!(widest(at(16)) > widest(at(32)));
        assert!(widest(at(32)) > widest(at(64)));
        assert!(widest(at(64)) > widest(full));
    }

    #[test]
    fn each_groove_set_fills_its_quadrant_between_label_and_rim() {
        for (_, detail) in DETAILS {
            let first = detail.grooves[0];
            assert!(
                first.radius - first.width / 2.0 > detail.label + 0.08,
                "the label needs solid disc around it: {detail:?}"
            );
            let mut inner_edge = detail.label;
            let mut span = 0.0;
            for g in detail.grooves {
                assert!(
                    g.radius - g.width / 2.0 > inner_edge + 0.03,
                    "{g:?} crowds its neighbour"
                );
                inner_edge = g.radius + g.width / 2.0;
                assert!(
                    ((g.from + g.to) / 2.0 + 135.0).abs() < 1e-9,
                    "{g:?} is off the upper-left diagonal"
                );
                assert!(
                    g.from >= -185.0 && g.to <= -85.0,
                    "{g:?} reaches into the solid upper right or lower left"
                );
                assert!(
                    g.to - g.from > span,
                    "outer grooves sweep further than inner ones"
                );
                span = g.to - g.from;
            }
            let pitches: Vec<f64> = detail
                .grooves
                .windows(2)
                .map(|pair| pair[1].radius - pair[0].radius)
                .collect();
            assert!(
                pitches.windows(2).all(|p| (p[0] - p[1]).abs() < 1e-9),
                "grooves are evenly spaced: {pitches:?}"
            );
            assert!(inner_edge < 0.92, "the outermost groove leaves no rim");
            if let Some(hole) = detail.hole {
                assert!(hole < detail.label / 2.0);
            }
        }
    }

    #[test]
    fn the_two_groove_sets_mirror_each_other_through_the_centre() {
        let start = |path: &str| -> (f64, f64) {
            let (x, y) = path[1..]
                .split(' ')
                .next()
                .unwrap()
                .split_once(',')
                .unwrap();
            (x.parse().unwrap(), y.parse().unwrap())
        };
        for (_, detail) in DETAILS {
            let record = Record::new(Canvas::MacOs, detail);
            let n = detail.grooves.len();
            assert_eq!(record.grooves.len(), 2 * n);
            for i in 0..n {
                let (ax, ay) = start(&record.grooves[i]);
                let (bx, by) = start(&record.grooves[n + i]);
                assert!((ax + bx - 1024.0).abs() < 0.2 && (ay + by - 1024.0).abs() < 0.2);
                assert!(ax < CENTRE, "the first set starts on the left");
            }
        }
    }

    #[test]
    fn the_disc_fits_inside_the_tile() {
        for canvas in [Canvas::MacOs, Canvas::Square] {
            let (inset, corner) = canvas.tile();
            for (_, detail) in DETAILS {
                let record = Record::new(canvas, detail);
                // The disc must clear the straight edges by a margin and stay inside the
                // rounded corners, which matter less as the circle touches only the edges.
                assert!(
                    CENTRE - record.radius > inset + 30.0,
                    "{canvas:?} {detail:?}"
                );
                assert!(corner < 512.0 - inset);
            }
        }
    }

    #[test]
    fn the_icns_holds_every_size_with_its_own_detail() {
        let icns = render_icns(ECHO).unwrap();
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );
        let mut entries = Vec::new();
        let mut at = 8;
        while at < icns.len() {
            let len = u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
            let png = &icns[at + 8..at + len];
            entries.push((
                &icns[at..at + 4],
                u32::from_be_bytes(png[16..20].try_into().unwrap()),
            ));
            at += len;
        }
        assert!(entries.contains(&(b"icp4".as_slice(), 16)));
        assert!(entries.contains(&(b"ic10".as_slice(), 1024)));
        assert_eq!(entries.len(), 10);
        let small = render_png(ECHO, Canvas::MacOs, 16).unwrap();
        assert_eq!(
            &icns[16..16 + small.len()],
            &small[..],
            "the 16 px entry is a 16 px render, not a shrunk 1024 px one"
        );
    }

    #[test]
    fn container_lengths_add_up() {
        let png = [1u8, 2, 3];
        let icns = icns(&[(b"ic07", &png), (b"ic08", &png)]);
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );
        let ico = ico(&[(16, &png), (256, &png)]);
        assert_eq!(ico.len(), 6 + 32 + 6);
        assert_eq!(ico[6 + 16], 0, "256 px is stored as 0");
    }
}
