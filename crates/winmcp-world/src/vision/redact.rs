//! The redact pass that every disk write of a vision map goes through.
//!
//! The person chose to keep the whole map on disk, so a new session reuses
//! it. This pass keeps sensitive text off the disk: it drops each element
//! whose text looks sensitive, and paints over its place in the stored frame.
//! In a later session the frame diff sees that the painted patch no longer
//! matches the screen, and re-reads that region live. So the text is read
//! fresh each time and never stored.
//!
//! The memory cache is not redacted: it lives and dies with the process.

use std::sync::LazyLock;

use image::{Rgb, RgbImage};
use regex::Regex;
use winmcp_core::Element;

/// An email address.
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\s@]+@[^\s@]+\.[^\s@]{2,}").unwrap());

/// Six or more digits, with single spaces, dashes, dots or slashes between
/// them: card, phone and account numbers, and one-time codes. Dates match
/// too, which costs only a re-read.
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d(?:[ \-./]?\d){5,}").unwrap());

/// A word of 20 or more characters without spaces: a key, a token, a hash.
static LONG_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_\-+/=]{20,}").unwrap());

/// Whether `text` looks like something that must not reach the disk.
pub fn is_sensitive(text: &str) -> bool {
    EMAIL.is_match(text)
        || DIGITS.is_match(text)
        || LONG_WORD.find_iter(text).any(|m| {
            let word = m.as_str();
            word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(|c| c.is_alphabetic())
        })
}

/// Drops the sensitive elements and paints over their rects in `frame`.
/// Rects are in frame pixels, as the cache keeps them.
pub fn redact(elements: &mut Vec<Element>, frame: &mut RgbImage) {
    elements.retain(|el| {
        if !is_sensitive(&el.name) {
            return true;
        }
        paint_over(frame, el);
        false
    });
}

/// A magenta and green check: no real UI looks like it, so the next diff is
/// sure to see a change there.
fn paint_over(frame: &mut RgbImage, el: &Element) {
    let r = el.rect;
    let x0 = r.x.max(0) as u32;
    let y0 = r.y.max(0) as u32;
    let x1 = ((r.x + r.width).max(0) as u32).min(frame.width());
    let y1 = ((r.y + r.height).max(0) as u32).min(frame.height());
    for y in y0..y1 {
        for x in x0..x1 {
            let colour = if (x / 4 + y / 4) % 2 == 0 {
                [255, 0, 255]
            } else {
                [0, 255, 0]
            };
            frame.put_pixel(x, y, Rgb(colour));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winmcp_core::{Rect, Source};

    #[test]
    fn plain_labels_stay() {
        for label in [
            "Save",
            "File",
            "Version 2.1.3",
            "100%",
            "2026",
            "Page 3 of 12",
            "Send to a friend",
            "",
        ] {
            assert!(!is_sensitive(label), "{label:?}");
        }
    }

    #[test]
    fn sensitive_text_goes() {
        for text in [
            "advik@example.com",
            "Mail me at a.b@mail.co.uk today",
            "4111 1111 1111 1111",
            "+1 555-123-4567",
            "Code: 482913",
            "Account 12345678",
            "sk_live_51HxAbCdEfGh1234567890",
            "token ghp_aB3dE5fG7hJ9kL1mN3pQ5rS7",
        ] {
            assert!(is_sensitive(text), "{text:?}");
        }
    }

    #[test]
    fn redact_drops_the_element_and_paints_over_it() {
        let el = |name: &str, x: i32| Element {
            id: String::new(),
            role: "text".into(),
            name: name.into(),
            rect: Rect {
                x,
                y: 10,
                width: 40,
                height: 20,
            },
            source: Source::Vision,
            confidence: Some(0.9),
        };
        let mut elements = vec![el("Save", 0), el("advik@example.com", 100)];
        let white = Rgb([255, 255, 255]);
        let mut frame = RgbImage::from_pixel(200, 50, white);
        redact(&mut elements, &mut frame);

        assert_eq!(elements.len(), 1);
        assert_eq!(elements[0].name, "Save");
        // the label's pixels are left alone, the email's are painted over
        assert_eq!(*frame.get_pixel(20, 20), white);
        assert_ne!(*frame.get_pixel(120, 20), white);
        assert_ne!(*frame.get_pixel(139, 29), white);
        assert_eq!(*frame.get_pixel(141, 20), white);
    }
}
