use std::io;
use std::thread;
use std::time::Duration;

use console::{Style, Term, measure_text_width, truncate_str};

pub const INDENT: &str = "  ";

const LOGO: [&str; 6] = [
    "     ██╗",
    "     ██║",
    "     ██║",
    "██   ██║",
    "╚█████╔╝",
    " ╚════╝ ",
];

const LOGO_PLAIN: [&str; 6] = [
    "     _  ",
    "    | | ",
    "    | | ",
    " _  | | ",
    "| |_| | ",
    " \\___/  ",
];

const GRADIENT: [u8; 6] = [217, 210, 203, 167, 161, 125];
const GLOW: u8 = 231;
const HALO: u8 = 224;
const GAP: &str = "   ";
const UTF8_MARKERS: [&str; 2] = ["utf-8", "utf8"];

const FRAME: Duration = Duration::from_millis(16);
const STEM_ROWS: usize = 3;
const TRACE_STEP: f32 = 0.35;
const TRACE_TAIL: f32 = 1.2;
const GLOW_SPAN: f32 = 0.6;
const HOOK_SPACING: f32 = 0.55;
const HOOK_TIP_DELAY: f32 = 1.0;
const SHIMMER_STEP: f32 = 0.45;
const SHIMMER_SLANT: f32 = 0.3;
const SHIMMER_CORE: f32 = 0.5;
const SHIMMER_EDGE: f32 = 1.1;

pub fn unicode_supported() -> bool {
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    if set("JASPE_ASCII").is_some() || set("TERM").is_some_and(|term| term == "dumb") {
        return false;
    }
    if cfg!(windows) {
        return true;
    }
    match set("LC_ALL")
        .or_else(|| set("LC_CTYPE"))
        .or_else(|| set("LANG"))
    {
        Some(locale) => {
            let lower = locale.to_lowercase();
            UTF8_MARKERS.iter().any(|marker| lower.contains(marker))
        }
        None => true,
    }
}

struct Logo {
    cells: Vec<Vec<char>>,
    keys: Vec<Vec<f32>>,
    width: usize,
}

impl Logo {
    fn new(lines: &[&str]) -> Logo {
        let cells: Vec<Vec<char>> = lines.iter().map(|line| line.chars().collect()).collect();
        let width = cells.iter().map(Vec::len).max().unwrap_or(0);
        let stem = cells
            .iter()
            .take(STEM_ROWS)
            .filter_map(|row| row.iter().position(|c| *c != ' '))
            .min()
            .unwrap_or(0);
        let keys = cells
            .iter()
            .enumerate()
            .map(|(row, chars)| {
                (0..chars.len())
                    .map(|col| {
                        if col >= stem {
                            row as f32
                        } else {
                            let tip = if row <= STEM_ROWS {
                                HOOK_TIP_DELAY
                            } else {
                                0.0
                            };
                            (STEM_ROWS + 1) as f32
                                + (width.saturating_sub(1 + col)) as f32 * HOOK_SPACING
                                + tip
                        }
                    })
                    .collect()
            })
            .collect();
        Logo { cells, keys, width }
    }

    fn rows(&self) -> usize {
        self.cells.len()
    }

    fn last_key(&self) -> f32 {
        self.cells
            .iter()
            .zip(&self.keys)
            .flat_map(|(chars, keys)| {
                chars
                    .iter()
                    .zip(keys)
                    .filter(|(c, _)| **c != ' ')
                    .map(|(_, k)| *k)
            })
            .fold(0.0, f32::max)
    }

    fn render(&self, color: impl Fn(usize, usize) -> Option<u8>) -> Vec<String> {
        self.cells
            .iter()
            .enumerate()
            .map(|(row, chars)| {
                let mut line = String::new();
                for col in 0..self.width {
                    let ch = chars.get(col).copied().unwrap_or(' ');
                    if ch == ' ' {
                        line.push(' ');
                        continue;
                    }
                    match color(row, col) {
                        Some(code) => line
                            .push_str(&Style::new().color256(code).bold().apply_to(ch).to_string()),
                        None => line.push(' '),
                    }
                }
                line
            })
            .collect()
    }

    fn resting(&self) -> Vec<String> {
        self.render(|row, _| Some(GRADIENT[row % GRADIENT.len()]))
    }

    fn traced(&self, t: f32) -> Vec<String> {
        self.render(|row, col| {
            let key = self.keys[row][col];
            if key > t {
                None
            } else if t - key < GLOW_SPAN {
                Some(GLOW)
            } else if t - key < TRACE_TAIL {
                Some(HALO)
            } else {
                Some(GRADIENT[row % GRADIENT.len()])
            }
        })
    }

    fn shimmered(&self, band: f32) -> Vec<String> {
        self.render(|row, col| {
            let distance = (row as f32 + col as f32 * SHIMMER_SLANT - band).abs();
            if distance < SHIMMER_CORE {
                Some(GLOW)
            } else if distance < SHIMMER_EDGE {
                Some(HALO)
            } else {
                Some(GRADIENT[row % GRADIENT.len()])
            }
        })
    }

    fn shimmer_end(&self) -> f32 {
        self.rows() as f32 + self.width as f32 * SHIMMER_SLANT + SHIMMER_EDGE
    }
}

fn reveal(line: &str, fraction: f32) -> String {
    let visible = (measure_text_width(line) as f32 * fraction.clamp(0.0, 1.0)).ceil() as usize;
    truncate_str(line, visible, "").into_owned()
}

fn compose(logo: Vec<String>, side: &[String], fraction: f32) -> Vec<String> {
    logo.into_iter()
        .enumerate()
        .map(|(row, art)| {
            let text = side
                .get(row)
                .map(|line| reveal(line, fraction))
                .unwrap_or_default();
            format!("{INDENT}{art}{GAP}{text}")
        })
        .collect()
}

fn frames(logo: &Logo, side: &[String]) -> Vec<Vec<String>> {
    let mut frames = Vec::new();
    let end = logo.last_key() + TRACE_TAIL;
    let mut t = -TRACE_STEP;
    while t <= end {
        frames.push(compose(logo.traced(t), side, 0.0));
        t += TRACE_STEP;
    }
    let finish = logo.shimmer_end();
    let mut band = -SHIMMER_EDGE;
    while band <= finish {
        let fraction = (band + SHIMMER_EDGE) / (finish + SHIMMER_EDGE);
        frames.push(compose(logo.shimmered(band), side, fraction));
        band += SHIMMER_STEP;
    }
    frames.push(compose(logo.resting(), side, 1.0));
    frames
}

fn current_logo() -> Logo {
    if unicode_supported() {
        Logo::new(&LOGO)
    } else {
        Logo::new(&LOGO_PLAIN)
    }
}

pub fn lines(side: &[String]) -> Vec<String> {
    let logo = current_logo();
    compose(logo.resting(), side, 1.0)
}

pub fn animate(side: &[String]) -> io::Result<()> {
    let logo = current_logo();
    let term = Term::stdout();
    let mut drawn = 0;
    for frame in frames(&logo, side) {
        if drawn > 0 {
            term.move_cursor_up(drawn)?;
        }
        for line in &frame {
            term.clear_line()?;
            term.write_line(line)?;
        }
        term.flush()?;
        drawn = frame.len();
        thread::sleep(FRAME);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| console::strip_ansi_codes(line).into_owned())
            .collect()
    }

    #[test]
    fn logos_have_matching_dimensions() {
        assert_eq!(LOGO.len(), LOGO_PLAIN.len());
        assert_eq!(LOGO.len(), GRADIENT.len());
        for logo in [&LOGO, &LOGO_PLAIN] {
            let first = measure_text_width(logo[0]);
            assert!(logo.iter().all(|line| measure_text_width(line) == first));
        }
        assert_eq!(
            measure_text_width(LOGO[0]),
            measure_text_width(LOGO_PLAIN[0])
        );
    }

    #[test]
    fn the_stem_is_drawn_before_the_hook() {
        for art in [&LOGO, &LOGO_PLAIN] {
            let logo = Logo::new(art);
            let stem_top = logo.keys[0][logo.cells[0].iter().position(|c| *c != ' ').unwrap()];
            let hook_tip = logo.keys[3][logo.cells[3].iter().position(|c| *c != ' ').unwrap()];
            assert_eq!(stem_top, 0.0);
            assert_eq!(hook_tip, logo.last_key());
        }
    }

    #[test]
    fn every_frame_keeps_the_same_shape() {
        let side = vec!["JASPE CLI".to_string(), "tagline".to_string()];
        for art in [&LOGO, &LOGO_PLAIN] {
            let logo = Logo::new(art);
            let all = frames(&logo, &side);
            assert!(
                all.len() > 20,
                "the animation should have enough frames to look smooth"
            );
            for frame in &all {
                assert_eq!(frame.len(), logo.rows());
                for line in plain(frame) {
                    let art_part: String =
                        line.chars().skip(INDENT.len()).take(logo.width).collect();
                    assert_eq!(art_part.chars().count(), logo.width);
                }
            }
            let first = plain(&all[0]);
            assert!(
                first.iter().all(|line| line.trim().is_empty()),
                "the first frame starts empty"
            );
        }
    }

    #[test]
    fn the_last_frame_is_the_resting_screen() {
        let side = vec![
            "JASPE CLI  v0".to_string(),
            "tagline".to_string(),
            String::new(),
        ];
        let logo = Logo::new(&LOGO);
        let last = frames(&logo, &side).pop().unwrap();
        assert_eq!(plain(&last), plain(&compose(logo.resting(), &side, 1.0)));
        assert!(plain(&last)[0].ends_with("JASPE CLI  v0"));
    }

    #[test]
    fn text_is_typed_in_progressively() {
        assert_eq!(reveal("abcdef", 0.0), "");
        assert_eq!(reveal("abcdef", 0.5), "abc");
        assert_eq!(reveal("abcdef", 1.0), "abcdef");
        assert_eq!(reveal("abc", 7.0), "abc");
    }
}
