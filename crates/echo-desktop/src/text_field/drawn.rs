//! What a field draws for its text, and the offset mapping between the two. The platform input
//! handler's UTF-16 ranges are counted in the drawn text, so an input method only ever sees and
//! addresses what is on screen; a masked field never hands it the real characters.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

const BULLET: char = '•';

/// How a field shows its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextDisplay {
    Plain,
    /// One bullet per grapheme, for secrets.
    Masked,
}

/// A field's text as drawn, beside the text it stands for.
pub(crate) struct Drawn<'a> {
    source: &'a str,
    display: TextDisplay,
    text: String,
}

impl<'a> Drawn<'a> {
    /// Line breaks, which an owner's text may carry but one shaped line cannot, draw as spaces;
    /// both are one byte, so plain offsets carry over unchanged.
    pub(crate) fn new(source: &'a str, display: TextDisplay) -> Self {
        let text = match display {
            TextDisplay::Plain => source.replace(['\r', '\n'], " "),
            TextDisplay::Masked => BULLET.to_string().repeat(source.graphemes(true).count()),
        };
        Self {
            source,
            display,
            text,
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// The drawn offset of source offset `offset`. Masked, an offset inside a grapheme lands
    /// after its bullet.
    pub(crate) fn offset(&self, offset: usize) -> usize {
        match self.display {
            TextDisplay::Plain => offset.min(self.text.len()),
            TextDisplay::Masked => {
                self.source
                    .grapheme_indices(true)
                    .take_while(|(index, _)| *index < offset)
                    .count()
                    * BULLET.len_utf8()
            }
        }
    }

    /// The source offset of drawn offset `offset`.
    pub(crate) fn source_offset(&self, offset: usize) -> usize {
        match self.display {
            TextDisplay::Plain => offset.min(self.source.len()),
            TextDisplay::Masked => self
                .source
                .grapheme_indices(true)
                .nth(offset / BULLET.len_utf8())
                .map_or(self.source.len(), |(index, _)| index),
        }
    }

    pub(crate) fn range(&self, range: &Range<usize>) -> Range<usize> {
        self.offset(range.start)..self.offset(range.end)
    }

    /// A source range in UTF-16 units of the drawn text.
    pub(crate) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let range = self.range(range);
        self.utf16_at(range.start)..self.utf16_at(range.end)
    }

    /// The source range a drawn UTF-16 range covers.
    pub(crate) fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let range = self.drawn_range_from_utf16(range);
        self.source_offset(range.start)..self.source_offset(range.end)
    }

    /// The drawn byte range a drawn UTF-16 range covers.
    pub(crate) fn drawn_range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        byte_offset(&self.text, range.start)..byte_offset(&self.text, range.end)
    }

    /// UTF-16 units of the drawn text before drawn offset `offset`.
    pub(crate) fn utf16_at(&self, offset: usize) -> usize {
        utf16_offset(&self.text, offset)
    }
}

/// UTF-16 units of `text` before byte offset `offset`, rounded down to a char boundary.
fn utf16_offset(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    text[..offset].encode_utf16().count()
}

/// The byte offset of UTF-16 offset `offset` in `text`, clamped to its end.
pub(crate) fn byte_offset(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (index, ch) in text.char_indices() {
        if utf16 >= offset {
            return index;
        }
        utf16 += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_round_trip_through_astral_characters() {
        let text = "a😀周";
        assert_eq!(utf16_offset(text, "a😀".len()), 3);
        assert_eq!(byte_offset(text, 3), "a😀".len());
        assert_eq!(byte_offset(text, 99), text.len());
        assert_eq!(utf16_offset(text, 2), 1);
    }

    #[test]
    fn plain_text_draws_as_itself_with_line_breaks_as_spaces() {
        let drawn = Drawn::new("a😀\n周", TextDisplay::Plain);
        assert_eq!(drawn.text(), "a😀 周");
        assert_eq!(drawn.offset(5), 5);
        assert_eq!(drawn.source_offset(6), 6);
        assert_eq!(drawn.range_to_utf16(&(1..5)), 1..3);
        assert_eq!(drawn.range_from_utf16(&(0..5)), 0.."a😀\n周".len());
    }

    #[test]
    fn masked_text_draws_one_bullet_per_grapheme() {
        let source = "k👩‍👩‍👧e\u{301}周";
        let drawn = Drawn::new(source, TextDisplay::Masked);
        assert_eq!(drawn.text(), "••••");
        assert!(!drawn.text().contains('k'));

        let family = "k".len().."k👩‍👩‍👧".len();
        assert_eq!(drawn.range(&family), 3..6);
        assert_eq!(drawn.range_to_utf16(&family), 1..2);
        assert_eq!(drawn.range_from_utf16(&(1..2)), family);

        assert_eq!(
            drawn.source_offset(drawn.offset(source.len())),
            source.len()
        );
        assert_eq!(drawn.range_from_utf16(&(0..4)), 0..source.len());
        assert_eq!(
            drawn.range_from_utf16(&(3..99)),
            source.len() - "周".len()..source.len()
        );
    }

    #[test]
    fn a_masked_offset_inside_a_grapheme_lands_after_its_bullet() {
        let source = "e\u{301}x";
        let drawn = Drawn::new(source, TextDisplay::Masked);
        assert_eq!(drawn.offset(1), 3);
        assert_eq!(drawn.source_offset(3), "e\u{301}".len());
        assert_eq!(drawn.source_offset(4), "e\u{301}".len());
    }

    #[test]
    fn empty_text_maps_every_offset_to_zero() {
        for display in [TextDisplay::Plain, TextDisplay::Masked] {
            let drawn = Drawn::new("", display);
            assert_eq!(drawn.text(), "");
            assert_eq!(drawn.offset(3), 0);
            assert_eq!(drawn.source_offset(3), 0);
            assert_eq!(drawn.range_from_utf16(&(0..9)), 0..0);
        }
    }
}
