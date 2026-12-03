// Four source pixels per logical pixel also cover scaled Windows taskbars.
pub(crate) const SIZE: u32 = 64;

pub(crate) fn compact_percent(title: &str) -> Option<u8> {
    let value = title.strip_suffix('%')?.parse::<f64>().ok()?;
    (0.0..=100.0).contains(&value).then(|| value.round() as u8)
}

// Three-column glyphs keep both the percent sign and two digits distinguishable
// in a single 16-pixel notification slot. Each entry is seven rows, top first.
const GLYPHS: [[u8; 7]; 11] = [
    [0b010, 0b101, 0b101, 0b101, 0b101, 0b101, 0b010], // 0
    [0b010, 0b110, 0b010, 0b010, 0b010, 0b010, 0b111], // 1
    [0b110, 0b001, 0b001, 0b010, 0b100, 0b100, 0b111], // 2
    [0b110, 0b001, 0b001, 0b010, 0b001, 0b001, 0b110], // 3
    [0b101, 0b101, 0b101, 0b111, 0b001, 0b001, 0b001], // 4
    [0b111, 0b100, 0b100, 0b110, 0b001, 0b001, 0b110], // 5
    [0b011, 0b100, 0b100, 0b110, 0b101, 0b101, 0b010], // 6
    [0b111, 0b001, 0b001, 0b010, 0b010, 0b100, 0b100], // 7
    [0b010, 0b101, 0b101, 0b010, 0b101, 0b101, 0b010], // 8
    [0b010, 0b101, 0b101, 0b011, 0b001, 0b001, 0b110], // 9
    [0b101, 0b001, 0b010, 0b010, 0b010, 0b100, 0b101], // %
];

fn text_columns(percent: u8) -> Vec<u8> {
    let mut columns = Vec::with_capacity(13);
    // At 100 the percent sign goes in the upper right, leaving full physical
    // pixels for the holes in both zeroes, even with a 16px Shell icon.
    let inline_sign = (percent < 100).then_some(b'%');
    for ch in percent.to_string().bytes().chain(inline_sign) {
        if !columns.is_empty() {
            columns.push(0);
        }
        if percent == 100 && ch == b'1' {
            columns.push(0b1111111);
            continue;
        }
        let glyph = if ch == b'%' { 10 } else { usize::from(ch - b'0') };
        for mask in [4, 2, 1] {
            let mut column = 0;
            for (row, bits) in GLYPHS[glyph].iter().enumerate() {
                if bits & mask != 0 {
                    column |= 1 << row;
                }
            }
            columns.push(column);
        }
    }
    columns
}

pub(crate) fn icon_rgba(percent: u8, foreground: u8) -> Vec<u8> {
    assert!(percent <= 100);
    let columns = text_columns(percent);
    let logo_width = if percent < 10 { 6.0 } else { 4.0 };
    let text_width = columns.len() as f32;
    let inline_width = if percent == 100 { 11.0 } else { text_width };
    let logo_left = (16.0 - logo_width - 1.0 - inline_width) * 0.5;
    let text_left = logo_left + logo_width + 1.0;
    let text_top = if percent == 100 { 5.0 } else { 4.0 };

    let mut pixels = vec![0; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        let py = (y as f32 + 0.5) * 16.0 / SIZE as f32;
        for x in 0..SIZE {
            let px = (x as f32 + 0.5) * 16.0 / SIZE as f32;
            // Draw the two stems and the inward-pointing chevron of the M.
            let mx = px - logo_left;
            let chevron_y = 4.5 + 3.5 * (1.0 - (2.0 * mx / logo_width - 1.0).abs());
            let in_logo = (0.0..logo_width).contains(&mx)
                && (4.0..12.0).contains(&py)
                && (mx < 1.0 || mx >= logo_width - 1.0 || (py - chevron_y).abs() < 1.0);

            let tx = px - text_left;
            let ty = py - text_top;
            let in_text = if (0.0..text_width).contains(&tx) && (0.0..8.0).contains(&ty) {
                let column = tx as usize;
                let row = [0, 1, 1, 2, 3, 4, 5, 6][ty as usize];
                columns[column] & (1 << row) != 0
            } else {
                false
            };
            let raised_sign = percent == 100 && (13.0..16.0).contains(&px) && (1.0..6.0).contains(&py)
                && [0b101, 0b001, 0b010, 0b100, 0b001][py as usize - 1] & (4 >> (px as usize - 13)) != 0;
            if in_logo || in_text || raised_sign {
                let offset = ((y * SIZE + x) * 4) as usize;
                pixels[offset..offset + 4].copy_from_slice(&[foreground, foreground, foreground, 255]);
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_only_valid_percentage_titles() {
        assert_eq!(compact_percent("0%"), Some(0));
        assert_eq!(compact_percent("64.4%"), Some(64));
        assert_eq!(compact_percent("64.5%"), Some(65));
        assert_eq!(compact_percent("100%"), Some(100));
        for invalid in ["—", "", "64", "3,302.02", "NaN%", "-1%", "100.1%"] {
            assert_eq!(compact_percent(invalid), None);
        }
    }

    #[test]
    fn all_integer_icons_have_a_separate_logo_and_distinct_readable_values() {
        let mut seen = std::collections::HashSet::new();
        for percent in 0..=100 {
            let pixels = icon_rgba(percent, 25);
            let mut rows = [0u16; 16];
            // Approximate Explorer shrinking the RGBA image to a 100% DPI icon.
            for (y, row) in rows.iter_mut().enumerate() {
                for x in 0..16 {
                    let mut ink = 0;
                    for sy in y * 4..y * 4 + 4 {
                        for sx in x * 4..x * 4 + 4 {
                            ink += usize::from(pixels[(sy * SIZE as usize + sx) * 4 + 3] > 0);
                        }
                    }
                    if ink >= 8 {
                        *row |= 1 << x;
                    }
                }
            }
            let gap = if percent < 10 { 7 } else { 4 };
            let extent = rows.iter().fold(0, |a, b| a | b);
            assert_eq!(extent & (1 << gap), 0, "M touches the value at {percent}%");
            assert_ne!(extent & ((1 << gap) - 1), 0);
            assert_ne!(extent >> (gap + 1), 0);
            assert!(seen.insert(rows), "duplicate bitmap at {percent}%");
        }
    }
}
