//! The redact pass that every disk write of a vision map goes through.
//!
//! STUB: it passes everything through for now, so screen text and pixels do
//! reach the disk. The person chose to build the real pass last. It will drop
//! or blank sensitive text (digit runs, emails, password-like fields) in both
//! the elements and the frame.

use image::RgbImage;
use winmcp_core::Element;

pub fn redact(_elements: &mut [Element], _frame: &mut RgbImage) {}
