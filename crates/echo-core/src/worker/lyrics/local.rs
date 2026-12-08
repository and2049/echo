//! The lyrics a local file brings itself, which follow that exact recording.

use crate::models::Lyrics;
use lofty::{file::TaggedFileExt, tag::ItemKey};
use std::path::Path;

/// A `.lrc` file of the same name beside the track first, then the lyrics in its tags.
pub(super) fn lyrics(path: &Path) -> Option<Lyrics> {
    sidecar(path).or_else(|| embedded(path))
}

fn sidecar(path: &Path) -> Option<Lyrics> {
    let bytes = std::fs::read(path.with_extension("lrc")).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // A file saved on Windows often opens with a byte order mark, which is not whitespace and
    // would keep the first line's stamp from being read as one.
    super::from_text(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

fn embedded(path: &Path) -> Option<Lyrics> {
    let file = lofty::read_from_path(path).ok()?;
    file.tags()
        .iter()
        .flat_map(|tag| {
            [ItemKey::Lyrics, ItemKey::UnsyncLyrics]
                .into_iter()
                .filter_map(|key| tag.get_string(key))
        })
        .find_map(super::from_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LyricKind;
    use lofty::{
        config::WriteOptions,
        tag::{Tag, TagExt, TagType},
    };

    fn write_silent_wav(path: &Path) {
        let data = [0u8; 16];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8_000u32.to_le_bytes());
        bytes.extend_from_slice(&16_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&data);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn tag_lyrics(path: &Path, text: &str) {
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::UnsyncLyrics, text.to_string());
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    #[test]
    fn a_track_without_lyrics_of_its_own_has_none() {
        let dir = super::super::cache::tests::TempDir::new("local-none");
        let track = dir.0.join("song.wav");
        assert_eq!(lyrics(&track), None, "missing file");
        write_silent_wav(&track);
        assert_eq!(lyrics(&track), None);
        std::fs::write(dir.0.join("song.lrc"), " \n").unwrap();
        assert_eq!(lyrics(&track), None, "empty sidecar");
    }

    #[test]
    fn embedded_lyrics_are_read_timed_or_plain() {
        let dir = super::super::cache::tests::TempDir::new("local-embedded");
        let track = dir.0.join("song.wav");
        write_silent_wav(&track);
        tag_lyrics(&track, "First\nSecond");
        let plain = lyrics(&track).unwrap();
        assert_eq!(plain.kind, LyricKind::Unsynced);
        assert_eq!(plain.lines.len(), 2);

        tag_lyrics(&track, "[00:01.00]First\n[00:02.00]Second");
        let timed = lyrics(&track).unwrap();
        assert_eq!(timed.kind, LyricKind::Synced);
        assert_eq!(timed.lines[1].start_ms, 2_000);
    }

    #[test]
    fn a_sidecar_wins_over_the_tags_and_may_open_with_a_byte_order_mark() {
        let dir = super::super::cache::tests::TempDir::new("local-sidecar");
        let track = dir.0.join("song.wav");
        write_silent_wav(&track);
        tag_lyrics(&track, "From the tags");
        std::fs::write(dir.0.join("song.lrc"), "\u{feff}[00:03.00]From the file\n").unwrap();
        let found = lyrics(&track).unwrap();
        assert_eq!(found.kind, LyricKind::Synced);
        assert_eq!(found.lines[0].start_ms, 3_000);
        assert_eq!(found.lines[0].text, "From the file");
    }
}
