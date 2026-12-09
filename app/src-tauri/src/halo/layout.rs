use unicode_segmentation::UnicodeSegmentation;

use super::constants::{DISPLAY_WIDTH_UNITS, TEXT_MAX_BYTES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollWindow {
    pub text: String,
    pub width: usize,
    pub utf8_bytes: usize,
    pub grapheme_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollLayout {
    pub normalized_text: String,
    pub windows: Vec<ScrollWindow>,
    pub display_width_units: usize,
    pub utf8_byte_budget: usize,
}

pub fn segment_graphemes(value: &str) -> Vec<&str> {
    value.graphemes(true).collect()
}

pub fn normalize_lyric_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut prev_space = false;
    for ch in value.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() && !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn code_point_is_wide(cp: u32) -> bool {
    (0x1100..=0x11FF).contains(&cp)
        || (0x2E80..=0x303E).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0x3130..=0x318F).contains(&cp)
        || (0x31A0..=0x31BF).contains(&cp)
        || (0x3200..=0x33FF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0xA960..=0xA97F).contains(&cp)
        || (0xAC00..=0xD7FF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF01..=0xFF60).contains(&cp)
        || (0xFFE0..=0xFFE6).contains(&cp)
        || (0x20000..=0x3FFFF).contains(&cp)
        || (0x2600..=0x27BF).contains(&cp)
        || (0x1F000..=0x1FAFF).contains(&cp)
}

fn is_combining_mark(ch: char) -> bool {
    let cp = ch as u32;
    (0x0300..=0x036F).contains(&cp)
        || (0x1AB0..=0x1AFF).contains(&cp)
        || (0x1DC0..=0x1DFF).contains(&cp)
        || (0x20D0..=0x20FF).contains(&cp)
        || (0xFE20..=0xFE2F).contains(&cp)
}

fn is_pictographic(cp: u32) -> bool {
    (0x2600..=0x27BF).contains(&cp)
        || (0x1F300..=0x1FAFF).contains(&cp)
        || (0x1F000..=0x1F02F).contains(&cp)
}

pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme.is_empty() {
        return 0;
    }
    if grapheme.contains('\u{FE0F}')
        || grapheme.contains('\u{20E3}')
        || grapheme.chars().any(|c| is_pictographic(c as u32))
    {
        return 2;
    }

    let mut has_base = false;
    for ch in grapheme.chars() {
        let cp = ch as u32;
        if cp == 0x200D || is_combining_mark(ch) {
            continue;
        }
        has_base = true;
        if code_point_is_wide(cp) {
            return 2;
        }
    }
    if has_base { 1 } else { 0 }
}

pub fn display_width(value: &str) -> usize {
    segment_graphemes(value)
        .into_iter()
        .map(grapheme_width)
        .sum()
}

pub fn fits_display(text: &str, width_budget: usize, byte_budget: usize) -> bool {
    display_width(text) <= width_budget && text.len() <= byte_budget
}

fn fits_without_scroll(text: &str, width_budget: usize, byte_budget: usize) -> bool {
    let has_wide = segment_graphemes(text)
        .into_iter()
        .any(|g| grapheme_width(g) > 1);
    let threshold = width_budget.saturating_sub(if has_wide { 1 } else { 0 });
    display_width(text) < threshold && text.len() <= byte_budget
}

fn create_window(text: String) -> ScrollWindow {
    let width = display_width(&text);
    let utf8_bytes = text.len();
    let grapheme_count = segment_graphemes(&text).len();
    ScrollWindow {
        text,
        width,
        utf8_bytes,
        grapheme_count,
    }
}

struct ScrollUnit {
    text: String,
    join_before: &'static str,
}

fn build_scroll_units(
    normalized: &str,
    width_budget: usize,
    byte_budget: usize,
) -> Result<Vec<ScrollUnit>, String> {
    let mut units = Vec::new();
    for (word_idx, word) in normalized.split(' ').enumerate() {
        let join_before = if word_idx > 0 { " " } else { "" };
        let graphemes = segment_graphemes(word);
        let has_wide = graphemes.iter().any(|g| grapheme_width(g) > 1);
        if !has_wide && fits_without_scroll(word, width_budget, byte_budget) {
            units.push(ScrollUnit {
                text: word.to_string(),
                join_before,
            });
            continue;
        }
        for (idx, g) in graphemes.into_iter().enumerate() {
            if !fits_display(g, width_budget, byte_budget) {
                return Err("A single grapheme cannot fit within the layout safety budget".into());
            }
            units.push(ScrollUnit {
                text: g.to_string(),
                join_before: if idx == 0 { join_before } else { "" },
            });
        }
    }
    Ok(units)
}

pub fn build_scroll_windows(
    value: &str,
    width_budget: Option<usize>,
    byte_budget: Option<usize>,
) -> Result<ScrollLayout, String> {
    let normalized = normalize_lyric_text(value);
    let width_budget = width_budget.unwrap_or(DISPLAY_WIDTH_UNITS).max(1);
    let byte_budget = byte_budget.unwrap_or(TEXT_MAX_BYTES).max(1);

    if normalized.is_empty() {
        return Ok(ScrollLayout {
            normalized_text: String::new(),
            windows: Vec::new(),
            display_width_units: width_budget,
            utf8_byte_budget: byte_budget,
        });
    }

    if fits_without_scroll(&normalized, width_budget, byte_budget) {
        let win = create_window(normalized.clone());
        return Ok(ScrollLayout {
            normalized_text: normalized,
            windows: vec![win],
            display_width_units: width_budget,
            utf8_byte_budget: byte_budget,
        });
    }

    let units = build_scroll_units(&normalized, width_budget, byte_budget)?;
    let mut windows = Vec::with_capacity(units.len());
    for start_idx in 0..units.len() {
        let mut text = units[start_idx].text.clone();
        for step in 1..units.len() {
            let unit_idx = (start_idx + step) % units.len();
            let next = &units[unit_idx];
            let sep = if unit_idx == 0 { " " } else { next.join_before };
            let candidate = format!("{text}{sep}{}", next.text);
            if !fits_display(&candidate, width_budget, byte_budget) {
                break;
            }
            text = candidate;
        }
        windows.push(create_window(text));
    }

    Ok(ScrollLayout {
        normalized_text: normalized,
        windows,
        display_width_units: width_budget,
        utf8_byte_budget: byte_budget,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_chinese_centers_without_scroll() {
        let layout = build_scroll_windows("你好世界", None, None).unwrap();
        assert_eq!(layout.windows.len(), 1);
        assert_eq!(layout.windows[0].text, "你好世界");
        assert_eq!(layout.windows[0].width, 8);
    }

    #[test]
    fn long_english_advances_by_whole_words() {
        let line = "Never gonna give you up never gonna let you down";
        let layout = build_scroll_windows(line, None, None).unwrap();
        assert!(layout.windows.len() > 1);
        assert!(layout.windows[0].text.starts_with("Never"));
        assert!(layout.windows[1].text.starts_with("gonna"));
        for w in &layout.windows {
            assert!(w.width <= DISPLAY_WIDTH_UNITS);
            assert!(w.utf8_bytes <= TEXT_MAX_BYTES);
        }
    }

    #[test]
    fn long_cjk_advances_by_grapheme_within_budget() {
        let line = "一二三四五六七八九十甲乙丙丁戊己庚辛";
        let layout = build_scroll_windows(line, None, None).unwrap();
        assert_eq!(layout.windows.len(), 18);
        assert!(layout.windows[0].text.starts_with("一二三"));
        assert!(layout.windows[1].text.starts_with("二三四"));
        for w in &layout.windows {
            assert!(w.width <= DISPLAY_WIDTH_UNITS);
            assert!(w.utf8_bytes <= TEXT_MAX_BYTES);
        }
    }
}
