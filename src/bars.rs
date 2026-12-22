//! Small bitmaps made of text. Every cell has a colour and a brightness, so
//! things can fade. A frame number moves them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    White,
    Green,
    Amber,
    Red,
}
use Hue::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub hue: Hue,
    /// 0 is as dark as the background, 1 is brightest.
    pub light: f32,
}

pub const fn ink(hue: Hue, light: f32) -> Ink {
    Ink { hue, light }
}

pub const BACKGROUND: u8 = 235;

impl Ink {
    /// The nearest of the 256 colours that every terminal has.
    pub fn color(self) -> u8 {
        let pick = |ramp: &[u8]| ramp[(self.light.clamp(0.0, 1.0) * (ramp.len() - 1) as f32).round() as usize];
        match self.hue {
            White => BACKGROUND + (self.light.clamp(0.0, 1.0) * 20.0).round() as u8,
            Green => pick(&[235, 22, 28, 65, 71, 78, 114]),
            Amber => pick(&[235, 238, 94, 137, 179, 215, 222]),
            Red => pick(&[235, 52, 88, 131, 167, 203, 210]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub ink: Ink,
    /// Colour of the lower half, when the character is an upper half block.
    pub lower: Option<Ink>,
}

pub type Cells = Vec<Cell>;

pub fn cell(ch: char, ink: Ink) -> Cell {
    Cell { ch, ink, lower: None }
}

pub fn text(s: &str, i: Ink) -> Cells {
    s.chars().map(|c| cell(c, i)).collect()
}

/// Two rows of pixels per line of text.
fn pixels(width: usize, height: usize, at: impl Fn(usize, usize) -> Option<Ink>) -> Vec<Cells> {
    let one = |x, y| match (at(x, y), if y + 1 < height { at(x, y + 1) } else { None }) {
        (None, None) => cell(' ', ink(White, 0.0)),
        (Some(a), None) => cell('▀', a),
        (None, Some(b)) => cell('▄', b),
        (Some(a), Some(b)) => Cell { ch: '▀', ink: a, lower: Some(b) },
    };
    (0..height).step_by(2).map(|y| (0..width).map(|x| one(x, y)).collect()).collect()
}

/// A font of three by five pixels.
fn glyph(c: char) -> [&'static str; 5] {
    match c {
        '0' | 'O' => ["###", "# #", "# #", "# #", "###"],
        '1' => [" # ", "## ", " # ", " # ", "###"],
        '2' => ["###", "  #", "###", "#  ", "###"],
        '3' => ["###", "  #", " ##", "  #", "###"],
        '4' => ["# #", "# #", "###", "  #", "  #"],
        '5' | 'S' => ["###", "#  ", "###", "  #", "###"],
        '6' => ["###", "#  ", "###", "# #", "###"],
        '7' => ["###", "  #", " # ", " # ", " # "],
        '8' => ["###", "# #", "###", "# #", "###"],
        '9' => ["###", "# #", "###", "  #", "###"],
        '%' => ["# #", "  #", " # ", "#  ", "# #"],
        'A' => ["###", "# #", "###", "# #", "# #"],
        'B' => ["## ", "# #", "## ", "# #", "###"],
        'E' => ["###", "#  ", "## ", "#  ", "###"],
        'H' => ["# #", "# #", "###", "# #", "# #"],
        'N' => ["#  #", "## #", "# ##", "#  #", "#  #"],
        'R' => ["###", "# #", "## ", "# #", "# #"],
        'U' => ["# #", "# #", "# #", "# #", "###"],
        _ => ["   "; 5],
    }
}

fn write(word: &str, shade: impl Fn(usize, usize) -> Ink) -> Vec<Cells> {
    let mut rows = [const { Vec::<bool>::new() }; 5];
    for (n, c) in word.chars().enumerate() {
        for (row, bits) in rows.iter_mut().zip(glyph(c)) {
            row.extend((n > 0).then_some(false));
            row.extend(bits.chars().map(|b| b == '#'));
        }
    }
    pixels(rows[0].len(), 5, |x, y| (y < 5 && rows[y][x]).then(|| shade(x, y)))
}

/// A soft light runs over the letters.
pub fn logo(frame: usize) -> Vec<Cells> {
    write("AHENOBARBUS", |x, y| {
        let wave = (x as f32 * 0.13 + y as f32 * 0.25 - frame as f32 * 0.151).sin();
        ink(White, 0.62 + wave * 0.34 - y as f32 * 0.03)
    })
}

/// A big percentage that gets darker towards the bottom.
pub fn number(percent: f32, hue: Hue) -> Vec<Cells> {
    write(&format!("{:.0}%", percent.clamp(0.0, 100.0)), |_, y| ink(hue, 1.0 - y as f32 * 0.12))
}

/// Spreads dots evenly, so fewer dots look like a darker shade.
fn sparse(x: usize, y: usize, amount: f32) -> bool {
    const ORDER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    (ORDER[y % 4][x % 4] as f32 + 0.5) / 16.0 < amount
}

pub const CHART: usize = 20;
/// Readings a chart can show: two per character.
pub const PAST: usize = CHART * 2;
const LINES: usize = 3;

/// Dots, two by four per character. `height` is from 0 to 12 per column.
fn dots(height: impl Fn(usize) -> f32, shade: impl Fn(usize, usize) -> Ink) -> Vec<Cells> {
    const BIT: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
    let tall = LINES * 4;
    let lit = |x: usize, up: usize| {
        let depth = height(x).round() as i32 - 1 - up as i32;
        // A solid edge, and below it dots that thin out.
        depth >= 0 && (depth < 2 || sparse(x, up, 0.85 - depth as f32 * 0.07))
    };
    let one = |line: usize, x: usize| {
        let mut bits = 0;
        for (dy, row) in BIT.iter().enumerate() {
            for (dx, bit) in row.iter().enumerate() {
                if lit(x * 2 + dx, tall - 1 - (line * 4 + dy)) {
                    bits |= bit;
                }
            }
        }
        cell(char::from_u32(0x2800 + bits).filter(|_| bits > 0).unwrap_or(' '), shade(x, line))
    };
    (0..LINES).map(|line| (0..CHART).map(|x| one(line, x)).collect()).collect()
}

/// The last readings, newest on the right. Old ones fade away, and whatever is
/// over the cap is red.
pub fn history(past: &[u32], cap: u32) -> Vec<Cells> {
    let value = |x: usize| (past.len() + x).checked_sub(PAST).map(|i| past[i]);
    dots(
        |x| value(x).map_or(0.0, |v| (v as f32 * 0.12).max(1.0)),
        |x, line| {
            let over = [value(x * 2), value(x * 2 + 1)].iter().any(|v| v.is_some_and(|v| v > cap));
            let age = x as f32 / (CHART - 1) as f32;
            ink(if over && line == 0 { Red } else { White }, 0.22 + age * 0.78)
        },
    )
}

/// A tank that fills up. The surface moves, the level is the number.
pub fn water(percent: f32, hue: Hue, frame: usize) -> Vec<Cells> {
    let t = frame as f32 * 0.1208;
    let height = |x: usize| {
        let x = x as f32;
        (percent * 0.12 + (x * 0.33 - t).sin() * 0.8 + (x * 0.14 + t * 0.5).sin() * 0.5).clamp(1.0, 12.0)
    };
    dots(height, |x, line| {
        let depth = (line as f32 - (LINES as f32 - height(x * 2) / 4.0)).max(0.0);
        ink(hue, 0.95 - depth * 0.25)
    })
}

/// One square per core. The harder it works, the brighter it is.
pub fn cores(busy: &[u32]) -> Cells {
    let wide = busy.len() <= 12;
    let mut out = vec![];
    for b in busy.iter().take(26) {
        out.push(cell('■', ink(White, 0.16 + (*b).min(100) as f32 / 100.0 * 0.84)));
        out.extend(wide.then(|| cell(' ', ink(White, 0.0))));
    }
    out
}

/// A bar whose end dissolves.
pub fn fade(percent: f32, width: usize) -> Cells {
    let end = percent.clamp(0.0, 100.0) / 100.0 * width as f32;
    let one = |i: usize| match end - i as f32 {
        left if left <= 0.0 => cell('·', ink(White, 0.2)),
        left => {
            let step = (left as usize).min(3);
            cell(['░', '▒', '▓', '█'][step], ink(White, 0.45 + step as f32 * 0.17))
        }
    };
    (0..width).map(one).collect()
}

/// Burns towards the bomb as macOS reports more heat, from 0 to 4.
pub fn fuse(heat: u64, width: usize, frame: usize) -> Cells {
    if heat >= 4 {
        let bang = ["*   ·   b o o m   ·   *", "·   *   b o o m   *   ·"][frame / 3 % 2];
        return format!("{bang:^width$}").chars().map(|c| cell(c, ink(Red, if frame % 6 < 3 { 1.0 } else { 0.6 }))).collect();
    }
    let spark = [0, width / 3, width * 2 / 3, width - 5][heat as usize];
    let hue = [White, Amber, Red, Red][heat as usize];
    let one = |i: usize| {
        if i == width - 1 {
            return cell('●', ink(hue, if heat >= 2 && frame % 6 < 3 { 0.7 } else { 1.0 }));
        }
        if heat == 0 {
            return cell('─', ink(White, 0.3));
        }
        match i as i32 - spark as i32 {
            0 => cell(['✶', '+', '✸', '*'][frame / 2 % 4], ink(hue, 1.0)),
            // The rope glows where the spark is about to be.
            d if d > 0 => cell('─', if d < 4 { ink(hue, 0.9 - d as f32 * 0.18) } else { ink(White, 0.3) }),
            // Ash, blinking out.
            d if d > -14 && sparse((i + frame / 3) % 4, i / 4 + frame / 5, 0.9 + d as f32 * 0.06) => {
                cell('·', ink(hue, 0.75 + d as f32 * 0.05))
            }
            _ => cell(' ', ink(White, 0.0)),
        }
    };
    (0..width).map(one).collect()
}

pub const TRAIN: usize = 26;

/// Every job is a train, so jobs can be compared at a glance. More CPU makes it
/// longer. Even an idle job shows its engine, and the last cars fade.
pub fn train(percent: f32, frame: usize) -> Cells {
    let end = ((percent.clamp(0.0, 100.0) / 100.0 * TRAIN as f32).round() as usize).max(3);
    let car: Vec<char> = if frame / 3 % 2 == 0 { "-]••[" } else { "-]oo[" }.chars().collect();
    let light = |back: usize| ink(White, (1.0 - back as f32 * 0.045).max(0.35));
    let one = |i: usize| match end.checked_sub(i + 1) {
        None => cell('─', ink(White, 0.2)),
        Some(back @ 0..=2) => cell(['>', '#', '#'][back], light(0)),
        Some(3) => cell('[', light(3)),
        Some(back) => cell(car[(back - 4) % car.len()], light(back)),
    };
    (0..TRAIN).map(one).collect()
}

/// One square per agent. Working ones breathe, the others only glow.
pub fn agents(all: usize, busy: usize, frame: usize) -> Cells {
    let most = TRAIN / 2;
    let mut out = vec![];
    for i in 0..most {
        let light = match i {
            _ if i < busy => 0.75 + (frame as f32 * 0.3323 - i as f32 * 0.9).sin() * 0.25,
            _ if i < all => 0.25,
            _ => 0.0,
        };
        let more = i == most - 1 && all > most;
        out.push(cell(
            if more {
                '+'
            } else if i < all {
                '■'
            } else {
                ' '
            },
            ink(White, light),
        ));
        out.push(cell(' ', ink(White, 0.0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_keeps_its_size() {
        for frame in 0..40 {
            for n in 0..=11 {
                let p = n as f32 * 10.0;
                assert_eq!(train(p, frame).len(), TRAIN);
                assert_eq!(fade(p, 14).len(), 14);
                assert_eq!(agents(n * 2, n, frame).len(), TRAIN);
                assert!(water(p, White, frame).iter().chain(&history(&vec![60; n * 8], 75)).all(|l| l.len() == CHART));
            }
            for heat in 0..5 {
                assert_eq!(fuse(heat, 58, frame).len(), 58);
            }
            assert!(logo(frame).iter().all(|l| l.len() == 44));
        }
        assert_eq!((number(100.0, White).len(), number(100.0, White)[0].len()), (3, 15));
        assert!([1, 8, 12, 14, 32].iter().all(|n| cores(&vec![60; *n]).len() <= 26));
    }
    #[test]
    fn every_job_shows_a_train() {
        let text = |p| train(p, 0).iter().map(|c| c.ch).collect::<String>();
        assert!(text(0.0).starts_with("##>───"));
        assert!(text(50.0).contains("[••]-[##>──"), "{}", text(50.0));
    }
    #[test]
    fn only_readings_over_the_cap_are_red() {
        let red = |v| history(&[v; PAST], 75).concat().iter().filter(|c| c.ink.hue == Red).count();
        assert_eq!((red(75), red(90)), (0, CHART));
    }
    #[test]
    fn old_readings_are_darker_and_fuller_charts_have_more_dots() {
        let chart = history(&[90; PAST], 75);
        assert!(chart[2][0].ink.light < chart[2][CHART - 1].ink.light);
        let count = |v: u32| history(&[v; PAST], 100).concat().iter().map(|c| (c.ch as u32 & 0xff).count_ones()).sum::<u32>();
        assert!(count(90) > count(50) && count(50) > count(10) && count(0) > 0);
    }
    #[test]
    fn brighter_ink_is_a_brighter_colour() {
        assert_eq!(ink(White, 0.0).color(), BACKGROUND);
        assert_eq!(ink(White, 1.0).color(), 255);
        assert!(ink(White, 0.5).color() > ink(White, 0.2).color());
    }
}
