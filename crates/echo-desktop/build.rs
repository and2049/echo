//! Renders the app icon files, then embeds the Windows app icon as resource ID 1.
//!
//! Every icon a bundle or archive ships is drawn by `echo-icon` from the default theme's
//! colors, so changing a default theme or the icon template updates every platform's icon on
//! the next build. Files are only rewritten when their bytes change, so a build with nothing to
//! update leaves the tree clean. Other themes need no files: the macOS Dock icon is rendered at
//! runtime for whichever theme is active (`src/dock_icon.rs`).
//!
//! - `icons/*.png`, `icons/icon.ico`: the Windows, Linux and tray icons, on a tile that fills
//!   the canvas.
//! - `icons/icon.icns`: the macOS icon, on the macOS icon grid.
//!
//! GPUI's Windows backend loads the window/taskbar icon from the executable's own resources via
//! `LoadImageW(module, 1)` — there is no runtime icon API (`WindowOptions::icon` is X11-only).
//!
//! Deliberately does NOT embed an RT_MANIFEST: gpui's default `windows-manifest` feature already
//! embeds one, and a second copy is a duplicate-resource link error.

use std::path::Path;

use echo_icon::{Canvas, IconColors, Rgb};

fn main() {
    app_icons();
    #[cfg(target_os = "windows")]
    windows_resources();
}

/// The theme the bundled icons are drawn from: `echo_core::theme::DEFAULT_DARK`.
const DARK_THEME: &str = "echo";

fn app_icons() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let dark = theme_colors(&root, DARK_THEME);

    let icons = root.join("icons");
    let render = |size: u32| {
        echo_icon::render_png(dark, Canvas::Square, size)
            .unwrap_or_else(|e| panic!("rendering icon: {e}"))
    };
    let icns = echo_icon::render_icns(dark).unwrap_or_else(|e| panic!("rendering icon: {e}"));
    let square = [16, 32, 48, 64, 128, 256, 512].map(render);
    let [s16, s32, s48, s64, s128, s256, s512] = &square;
    let ico = echo_icon::ico(&[
        (16, s16),
        (32, s32),
        (48, s48),
        (64, s64),
        (128, s128),
        (256, s256),
    ]);
    for (name, bytes) in [
        ("32x32.png", s32),
        ("64x64.png", s64),
        ("128x128.png", s128),
        ("128x128@2x.png", s256),
        ("icon.png", s512),
        ("icon.icns", &icns),
        ("icon.ico", &ico),
    ] {
        write_if_changed(&icons.join(name), bytes);
    }
}

/// Reads a bundled theme's base colors.
fn theme_colors(root: &Path, name: &str) -> IconColors {
    let path = root.join(format!("themes/{name}.toml"));
    println!("cargo:rerun-if-changed={}", path.display());
    let theme = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
    // The base keys are plain `key = "#rrggbb"` lines; a full TOML parser would be the only
    // reason for one more build dependency.
    let color = |key: &str| {
        theme
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .and_then(|(_, v)| Rgb::from_hex(v.split('#').nth(1)?.get(..6)?))
            .unwrap_or_else(|| panic!("{} has no #rrggbb `{key}`", path.display()))
    };
    IconColors {
        primary: color("primary"),
        secondary: color("secondary"),
        background: color("background"),
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        std::fs::write(path, bytes).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
    }
}

#[cfg(target_os = "windows")]
fn windows_resources() {
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../icons/icon.ico");
    let icon = icon
        .canonicalize()
        .expect("icons/icon.ico must exist at the workspace root");
    // canonicalize() yields a \\?\-prefixed path, which rc.exe rejects.
    let icon_escaped = icon
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "\\\\");

    let pkg_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut parts = pkg_version
        .split('.')
        .map(|part| part.parse::<u16>().unwrap_or(0))
        .chain(std::iter::repeat(0));
    let file_version = format!(
        "{},{},{},{}",
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );

    let rc_content = format!(
        r#"1 ICON "{icon_escaped}"

1 VERSIONINFO
FILEVERSION {file_version}
PRODUCTVERSION {file_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "echo\0"
            VALUE "FileVersion", "{pkg_version}\0"
            VALUE "ProductName", "echo\0"
            VALUE "ProductVersion", "{pkg_version}\0"
            VALUE "CompanyName", "echo\0"
            VALUE "OriginalFilename", "echo-desktop.exe\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("echo_resources.rc");
    std::fs::write(&rc_path, rc_content).unwrap();

    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
