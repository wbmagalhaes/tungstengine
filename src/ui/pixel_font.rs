use super::{Rect, TextRec, UI};
use crate::color::Color;

pub const PIXEL_ROWS: usize = 5;

type Glyph = [&'static str; PIXEL_ROWS];

const BLANK: Glyph = ["...", "...", "...", "...", "..."];

fn fold(ch: char) -> char {
    let up = ch.to_uppercase().next().unwrap_or(ch);
    match up {
        'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'A',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'O',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'Ç' => 'C',
        other => other,
    }
}

pub fn pixel_glyph(ch: char) -> Glyph {
    match fold(ch) {
        'A' => [".#.", "#.#", "###", "#.#", "#.#"],
        'B' => ["##.", "#.#", "##.", "#.#", "##."],
        'C' => [".##", "#..", "#..", "#..", ".##"],
        'D' => ["##.", "#.#", "#.#", "#.#", "##."],
        'E' => ["###", "#..", "##.", "#..", "###"],
        'F' => ["###", "#..", "##.", "#..", "#.."],
        'G' => [".##", "#..", "#.#", "#.#", ".##"],
        'H' => ["#.#", "#.#", "###", "#.#", "#.#"],
        'I' => ["###", ".#.", ".#.", ".#.", "###"],
        'J' => ["..#", "..#", "..#", "#.#", ".#."],
        'K' => ["#.#", "#.#", "##.", "#.#", "#.#"],
        'L' => ["#..", "#..", "#..", "#..", "###"],
        'M' => ["#.#", "###", "###", "#.#", "#.#"],
        'N' => ["##.", "#.#", "#.#", "#.#", "#.#"],
        'O' => [".#.", "#.#", "#.#", "#.#", ".#."],
        'P' => ["##.", "#.#", "##.", "#..", "#.."],
        'Q' => [".#.", "#.#", "#.#", "##.", ".##"],
        'R' => ["##.", "#.#", "##.", "#.#", "#.#"],
        'S' => [".##", "#..", ".#.", "..#", "##."],
        'T' => ["###", ".#.", ".#.", ".#.", ".#."],
        'U' => ["#.#", "#.#", "#.#", "#.#", "###"],
        'V' => ["#.#", "#.#", "#.#", "#.#", ".#."],
        'W' => ["#.#", "#.#", "###", "###", "#.#"],
        'X' => ["#.#", "#.#", ".#.", "#.#", "#.#"],
        'Y' => ["#.#", "#.#", ".#.", ".#.", ".#."],
        'Z' => ["###", "..#", ".#.", "#..", "###"],
        '0' => ["###", "#.#", "#.#", "#.#", "###"],
        '1' => [".#.", "##.", ".#.", ".#.", "###"],
        '2' => ["##.", "..#", ".#.", "#..", "###"],
        '3' => ["##.", "..#", ".#.", "..#", "##."],
        '4' => ["#.#", "#.#", "###", "..#", "..#"],
        '5' => ["###", "#..", "##.", "..#", "##."],
        '6' => [".##", "#..", "###", "#.#", "###"],
        '7' => ["###", "..#", ".#.", ".#.", ".#."],
        '8' => ["###", "#.#", "###", "#.#", "###"],
        '9' => ["###", "#.#", "###", "..#", "##."],
        '%' => ["#.#", "..#", ".#.", "#..", "#.#"],
        '/' => ["..#", "..#", ".#.", "#..", "#.."],
        '-' => ["...", "...", "###", "...", "..."],
        '+' => ["...", ".#.", "###", ".#.", "..."],
        '?' => ["##.", "..#", ".#.", "...", ".#."],
        '#' => ["#.#", "###", "#.#", "###", "#.#"],
        '>' => ["#..", ".#.", "..#", ".#.", "#.."],
        '<' => ["..#", ".#.", "#..", ".#.", "..#"],
        '=' => ["...", "###", "...", "###", "..."],
        '*' => ["...", "#.#", ".#.", "#.#", "..."],
        '[' => ["##", "#.", "#.", "#.", "##"],
        ']' => ["##", ".#", ".#", ".#", "##"],
        '\\' => ["#..", "#..", ".#.", "..#", "..#"],
        '`' => ["#.", ".#", "..", "..", ".."],
        '\'' => ["#", "#", ".", ".", "."],
        ';' => [".", "#", ".", "#", "#"],
        '.' => [".", ".", ".", ".", "#"],
        ',' => [".", ".", ".", "#", "#"],
        ':' => [".", "#", ".", "#", "."],
        '!' => ["#", "#", "#", ".", "#"],
        ' ' => ["..", "..", "..", "..", ".."],
        _ => BLANK,
    }
}

fn cell(px: f32) -> f32 {
    px.round().max(1.0)
}

pub fn pixel_text_size(px: f32, text: &str) -> (f32, f32) {
    let px = cell(px);
    let cols: usize = text.chars().map(|c| pixel_glyph(c)[0].len() + 1).sum();
    (cols.saturating_sub(1) as f32 * px, PIXEL_ROWS as f32 * px)
}

impl UI {
    pub fn pixel_text(&mut self, x: f32, y: f32, px: f32, text: &str, color: Color, z: f32) -> f32 {
        let px = cell(px);
        let (x, y) = (x.round(), y.round());
        let (w, h) = pixel_text_size(px, text);
        if self.record_texts && color.a > 0.05 && !text.trim().is_empty() {
            self.texts.push(TextRec {
                text: text.to_string(),
                rect: Rect::new(x, y, w, h).with_z(z),
                alpha: color.a,
            });
        }
        let mut pen = x;
        for ch in text.chars() {
            let glyph = pixel_glyph(ch);
            for (row, line) in glyph.iter().enumerate() {
                let bits = line.as_bytes();
                let mut col = 0;
                while col < bits.len() {
                    if bits[col] != b'#' {
                        col += 1;
                        continue;
                    }
                    let start = col;
                    while col < bits.len() && bits[col] == b'#' {
                        col += 1;
                    }
                    let run = Rect::new(
                        pen + start as f32 * px,
                        y + row as f32 * px,
                        (col - start) as f32 * px,
                        px,
                    );
                    self.fill(run.with_z(z), color);
                }
            }
            pen += (glyph[0].len() + 1) as f32 * px;
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Pointer;

    #[test]
    fn every_glyph_is_five_even_rows() {
        let set = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789%/-+?#<>.,:! =*[]\\`';";
        for ch in set.chars() {
            let g = pixel_glyph(ch);
            assert!(g.iter().all(|r| r.len() == g[0].len()), "{ch}");
        }
        assert_eq!(pixel_glyph('ç'), pixel_glyph('C'));
        assert_eq!(pixel_glyph('a'), pixel_glyph('A'));
    }

    #[test]
    fn text_is_snapped_to_whole_pixels_and_merges_runs() {
        let mut ui = UI::new();
        ui.record_texts = true;
        ui.begin(200.0, 100.0, 0.016, Pointer::default());
        let w = ui.pixel_text(10.4, 20.6, 2.2, "12.1%", Color::WHITE, 1.0);
        assert_eq!(w, pixel_text_size(2.0, "12.1%").0);
        assert_eq!(pixel_text_size(2.0, "1").0, 6.0);
        assert!(
            ui.draws
                .iter()
                .all(|d| d.min[0].fract() == 0.0 && d.min[1].fract() == 0.0)
        );
        assert!(ui.draws.iter().any(|d| d.max[0] - d.min[0] == 6.0));
        assert_eq!(ui.texts[0].text, "12.1%");
    }
}
