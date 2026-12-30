//! Joins the text runs and the detector's regions into one element list.
//!
//! A region with text in it is a labelled control, a region without text is
//! an icon, and text outside every region is plain text.

use winmcp_core::{Element, Rect, Source};

use super::detect::Region;
use super::ocr::TextRun;

/// A text run belongs to a region when at least this much of it is inside.
const INSIDE: f32 = 0.6;

/// Elements in image pixels, without ids. Ids come from [`number`], once the
/// whole map is known.
pub fn join(texts: &[TextRun], regions: &[Region]) -> Vec<Element> {
    let mut owner: Vec<Option<usize>> = vec![None; texts.len()];
    for (t, text) in texts.iter().enumerate() {
        // the smallest region that holds the text, so a panel does not
        // swallow the button inside it
        owner[t] = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| covered(&text.rect, &r.rect) >= INSIDE)
            .min_by_key(|(_, r)| area(&r.rect))
            .map(|(i, _)| i);
    }

    let mut out = Vec::new();
    for (i, region) in regions.iter().enumerate() {
        let mut inside: Vec<&TextRun> = texts
            .iter()
            .zip(&owner)
            .filter(|(_, o)| **o == Some(i))
            .map(|(t, _)| t)
            .collect();
        inside.sort_by_key(|t| (t.rect.y, t.rect.x));
        let name = inside
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let confidence = inside.iter().map(|t| t.score).fold(region.score, f32::min);
        out.push(element(
            if inside.is_empty() { "icon" } else { "control" },
            name,
            region.rect,
            confidence,
        ));
    }
    for (text, o) in texts.iter().zip(&owner) {
        if o.is_none() {
            out.push(element("text", text.text.clone(), text.rect, text.score));
        }
    }
    out
}

fn element(role: &str, name: String, rect: Rect, confidence: f32) -> Element {
    Element {
        id: String::new(),
        role: role.into(),
        name,
        rect,
        source: Source::Vision,
        confidence: Some(confidence),
    }
}

/// Moves image-pixel rects to the screen, sorts in reading order (by row,
/// then left to right), and numbers the elements `v1`, `v2`, and so on.
pub fn number(mut elements: Vec<Element>, origin_x: i32, origin_y: i32) -> Vec<Element> {
    for el in &mut elements {
        el.rect.x += origin_x;
        el.rect.y += origin_y;
    }
    // top to bottom, then cut into rows: an element joins the row when its
    // centre is within half the row's first element's height, so a slightly
    // taller button does not break a row
    elements.sort_by_key(|e| (centre_y(&e.rect), e.rect.x));
    let mut rows: Vec<Vec<Element>> = Vec::new();
    for el in elements {
        match rows.last_mut() {
            Some(row) if centre_y(&el.rect) - centre_y(&row[0].rect) <= row[0].rect.height / 2 => {
                row.push(el)
            }
            _ => rows.push(vec![el]),
        }
    }
    let mut elements = Vec::new();
    for mut row in rows {
        row.sort_by_key(|e| e.rect.x);
        elements.extend(row);
    }
    for (i, el) in elements.iter_mut().enumerate() {
        el.id = format!("v{}", i + 1);
    }
    elements
}

fn centre_y(r: &Rect) -> i32 {
    r.y + r.height / 2
}

pub fn area(r: &Rect) -> i64 {
    r.width.max(0) as i64 * r.height.max(0) as i64
}

pub fn intersection(a: &Rect, b: &Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (right > x && bottom > y).then_some(Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

/// How much of `inner` lies inside `outer`, from 0 to 1.
fn covered(inner: &Rect, outer: &Rect) -> f32 {
    let total = area(inner);
    if total == 0 {
        return 0.0;
    }
    intersection(inner, outer).map_or(0.0, |i| area(&i) as f32 / total as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn text(rect: Rect, s: &str, score: f32) -> TextRun {
        TextRun {
            rect,
            text: s.into(),
            score,
        }
    }

    #[test]
    fn text_in_a_region_names_it() {
        let regions = [
            Region {
                rect: r(0, 0, 100, 40),
                score: 0.8,
            },
            Region {
                rect: r(200, 0, 30, 30),
                score: 0.4,
            },
        ];
        let texts = [
            text(r(10, 10, 60, 20), "Save", 0.95),
            text(r(10, 100, 80, 20), "Status: ready", 0.9),
        ];
        let els = join(&texts, &regions);
        assert_eq!(els.len(), 3);
        assert_eq!(
            (els[0].role.as_str(), els[0].name.as_str()),
            ("control", "Save")
        );
        assert_eq!(els[0].confidence, Some(0.8));
        assert_eq!((els[1].role.as_str(), els[1].name.as_str()), ("icon", ""));
        assert_eq!(els[2].role, "text");
        assert!(els.iter().all(|e| e.source == Source::Vision));
    }

    #[test]
    fn the_smallest_region_wins() {
        let regions = [
            Region {
                rect: r(0, 0, 500, 500),
                score: 0.5,
            },
            Region {
                rect: r(10, 10, 100, 30),
                score: 0.5,
            },
        ];
        let els = join(&[text(r(20, 15, 50, 20), "OK", 0.9)], &regions);
        assert_eq!(els[0].name, "");
        assert_eq!(els[1].name, "OK");
    }

    #[test]
    fn numbering_reads_rows_left_to_right() {
        let mut els = join(
            &[
                text(r(300, 12, 50, 20), "c", 0.9),
                text(r(10, 100, 50, 20), "d", 0.9),
                text(r(10, 10, 50, 24), "a", 0.9),
                text(r(150, 8, 50, 20), "b", 0.9),
            ],
            &[],
        );
        els = number(els, 1000, 2000);
        let names: Vec<_> = els
            .iter()
            .map(|e| (e.id.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(names, [("v1", "a"), ("v2", "b"), ("v3", "c"), ("v4", "d")]);
        assert_eq!((els[0].rect.x, els[0].rect.y), (1010, 2010));
    }
}
