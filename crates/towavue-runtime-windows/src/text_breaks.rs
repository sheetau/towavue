//! Windows ICU boundaries in Unicode scalar offsets for the UI's glyph rows.

use windows::Win32::Globalization::{
    U_ZERO_ERROR, UBRK_CHARACTER, UBRK_LINE, UBreakIterator, UBreakIteratorType, ubrk_close,
    ubrk_next, ubrk_open,
};

pub struct TextBreaks {
    pub lines: Vec<usize>,
    pub graphemes: Vec<usize>,
}

/// Both lists exclude the start and include the end of nonempty text.
pub fn text_breaks(text: &str) -> Option<TextBreaks> {
    let wide: Vec<_> = text.encode_utf16().collect();
    let boundaries = |kind: UBreakIteratorType| {
        struct IteratorHandle(*mut UBreakIterator);
        impl Drop for IteratorHandle {
            fn drop(&mut self) {
                // SAFETY: the sole owner closes the non-null handle before wide is dropped.
                unsafe { ubrk_close(self.0) };
            }
        }

        let length = i32::try_from(wide.len()).ok()?;
        let mut status = U_ZERO_ERROR;
        // SAFETY: ICU borrows the immutable, length-delimited buffer for this iterator.
        // A null locale selects the Windows ICU default. Negative status codes are warnings.
        let raw = unsafe {
            ubrk_open(
                kind,
                windows::core::PCSTR::null(),
                wide.as_ptr(),
                length,
                &mut status,
            )
        };
        if raw.is_null() {
            return None;
        }
        let iterator = IteratorHandle(raw);
        if status.0 > 0 {
            return None;
        }
        let mut chars = text.chars();
        let (mut units, mut scalars) = (0, 0);
        let mut breaks = Vec::new();
        loop {
            // SAFETY: the live iterator is used synchronously on this thread only.
            let next = unsafe { ubrk_next(iterator.0) };
            if next < 0 {
                break;
            }
            while units < next as usize {
                units += chars.next()?.len_utf16();
                scalars += 1;
            }
            breaks.push(scalars);
        }
        Some(breaks)
    };
    Some(TextBreaks {
        lines: boundaries(UBRK_LINE)?,
        graphemes: boundaries(UBRK_CHARACTER)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_boundaries_keep_words_clusters_and_japanese_punctuation_together() {
        let breaks = text_breaks("A😀 e\u{301}cho test").expect("Windows ICU");
        assert_eq!(breaks.graphemes, [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        assert!(breaks.lines.contains(&3) && breaks.lines.contains(&9));
        assert!(!breaks.lines.iter().any(|i| (4..9).contains(i)));
        assert_eq!(text_breaks("山「花」海").expect("ICU").lines, [1, 4, 5]);
        assert!(text_breaks("").expect("empty").lines.is_empty());
    }
}
