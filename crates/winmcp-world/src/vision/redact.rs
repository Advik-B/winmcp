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
//!
//! The detection is leakguard's: emails, cards (Luhn), IBANs (mod-97),
//! phone numbers, IP and MAC addresses, JWTs, private keys, cloud and service
//! tokens, and high-entropy secrets. One rule of our own adds what it leaves
//! out: plain runs of digits, such as one-time codes and account numbers.

use std::sync::LazyLock;

use image::{Rgb, RgbImage};
use leakguard::detectors::{HighEntropy, PhoneNumber};
use leakguard::{FnDetector, Kind, Match, Redactor};
use regex::Regex;
use winmcp_core::Element;

/// Six or more digits, with single spaces, dashes, dots or slashes between
/// them. Dates match too, which costs only a re-read.
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d(?:[ \-./]?\d){5,}").unwrap());

/// Every built-in detector, plus the two that leakguard leaves opt-in, plus
/// the digit runs.
static REDACTOR: LazyLock<Redactor> = LazyLock::new(|| {
    Redactor::new()
        .with_detector(PhoneNumber)
        .with_detector(HighEntropy::default())
        .with_detector(FnDetector::new(
            Kind::Custom("DIGIT_RUN"),
            |input: &str, out: &mut Vec<Match>| {
                out.extend(DIGITS.find_iter(input).map(|m| Match {
                    kind: Kind::Custom("DIGIT_RUN"),
                    start: m.start(),
                    end: m.end(),
                }));
            },
        ))
});

/// Whether `text` looks like something that must not reach the disk.
pub fn is_sensitive(text: &str) -> bool {
    REDACTOR.is_dirty(text)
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
            "Internationalization",
            r"C:\Users\Public\Documents",
            "Recently opened files",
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
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJlLXZhbHVl",
            "Zx9Qw3Er7Ty1Ui5Op2AsDf",
            "GB82 WEST 1234 5698 7654 32",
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
