//! Small graphs and markers, one line high. Every cell has a colour and a
//! brightness, so things can fade. A frame number moves them.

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
    /// 0 almost disappears into the background, 1 stands out most.
    pub light: f32,
}

pub const fn ink(hue: Hue, light: f32) -> Ink {
    Ink { hue, light }
}

impl Ink {
    /// The nearest of the 256 colours that every terminal has. `day`: the
    /// terminal is light, so strong means dark.
    pub fn color(self, day: bool) -> u8 {
        let light = self.light.clamp(0.0, 1.0);
        let pick = |ramp: [u8; 7]| ramp[(light * 6.0).round() as usize];
        match (self.hue, day) {
            (White, false) => 235 + (light * 20.0).round() as u8,
            (Green, false) => pick([235, 22, 28, 65, 71, 78, 114]),
            (Amber, false) => pick([235, 238, 94, 137, 179, 215, 222]),
            (Red, false) => pick([235, 238, 95, 131, 167, 203, 210]),
            (White, true) => 253 - (light * 20.0).round() as u8,
            (Green, true) => pick([253, 151, 114, 71, 34, 28, 22]),
            (Amber, true) => pick([253, 223, 179, 172, 136, 130, 94]),
            (Red, true) => pick([253, 217, 174, 167, 160, 124, 88]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub ink: Ink,
}

pub type Cells = Vec<Cell>;

pub fn cell(ch: char, ink: Ink) -> Cell {
    Cell { ch, ink }
}

pub fn text(s: &str, i: Ink) -> Cells {
    s.chars().map(|c| cell(c, i)).collect()
}

/// Spreads dots evenly, so fewer dots look like a darker shade.
fn sparse(x: usize, y: usize, amount: f32) -> bool {
    const ORDER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    (ORDER[y % 4][x % 4] as f32 + 0.5) / 16.0 < amount
}

/// Width of every graph, so all of them line up. Less in a narrow window.
pub const WIDE: usize = 26;
/// Readings the chart can show: two per character.
pub const PAST: usize = WIDE * 2;

/// The last readings as dots, newest on the right. Old ones fade away, and
/// whatever is over the cap is red.
pub fn history(past: &[u32], cap: u32, width: usize) -> Cells {
    // Dots of the left and right column, from the bottom up.
    const LEFT: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47];
    const RIGHT: [u32; 5] = [0, 0x80, 0xa0, 0xb0, 0xb8];
    let value = |x: usize| (past.len() + x).checked_sub(width * 2).map(|i| past[i]);
    let dots = |x: usize| value(x).map_or(0, |v| (v.min(100) as usize).div_ceil(25).max(1));
    let one = |x: usize| {
        let bits = LEFT[dots(x * 2)] | RIGHT[dots(x * 2 + 1)];
        let over = [value(x * 2), value(x * 2 + 1)].iter().any(|v| v.is_some_and(|v| v > cap));
        let light = 0.22 + x as f32 / (width.max(2) - 1) as f32 * 0.78;
        match char::from_u32(0x2800 + bits) {
            Some(ch) if bits > 0 => cell(ch, ink(if over { Red } else { White }, light)),
            // No reading yet.
            _ => cell('⣀', ink(White, 0.14)),
        }
    };
    (0..width).map(one).collect()
}

/// A thin bar of dots whose end dissolves.
pub fn level(percent: f32, hue: Hue, width: usize) -> Cells {
    let end = percent.clamp(0.0, 100.0) / 100.0 * width as f32;
    let one = |i: usize| match end - i as f32 {
        left if left <= 0.0 => cell('⠤', ink(White, 0.14)),
        left => cell('⠶', ink(hue, 0.35 + left.min(5.0) * 0.1)),
    };
    (0..width).map(one).collect()
}

/// Burns towards the bomb as macOS reports more heat, from 0 to 4. There is no
/// bomb while all is well.
pub fn fuse(heat: u64, width: usize, frame: usize) -> Cells {
    if heat == 0 {
        return vec![cell('⠤', ink(White, 0.14)); width];
    }
    if heat >= 4 {
        let bang =
            if width < 19 { ["* BOOM *", "· BOOM ·"] } else { ["*  ·  b o o m  ·  *", "·  *  b o o m  *  ·"] }[frame / 3 % 2];
        return format!("{bang:^width$}").chars().map(|c| cell(c, ink(Red, if frame % 6 < 3 { 1.0 } else { 0.6 }))).collect();
    }
    let spark = [0, width / 3, width * 2 / 3, width.saturating_sub(5)][heat as usize];
    let hue = [White, Amber, Red, Red][heat as usize];
    let one = |i: usize| {
        if i == width - 1 {
            return cell('●', ink(hue, if heat >= 2 && frame % 6 < 3 { 0.7 } else { 1.0 }));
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

/// Every job is a train, so jobs can be compared at a glance. More CPU makes it
/// longer. Even an idle job shows its engine, and the last cars fade.
pub fn train(percent: f32, frame: usize, width: usize) -> Cells {
    let end = ((percent.clamp(0.0, 100.0) / 100.0 * width as f32).round() as usize).max(3);
    let car: Vec<char> = if frame / 3 % 2 == 0 { "-]••[" } else { "-]oo[" }.chars().collect();
    let light = |back: usize| ink(White, (1.0 - back as f32 * 0.045).max(0.35));
    let one = |i: usize| match end.checked_sub(i + 1) {
        None => cell('─', ink(White, 0.2)),
        Some(back @ 0..=2) => cell(['>', '#', '#'][back], light(0)),
        Some(3) => cell('[', light(3)),
        Some(back) => cell(car[(back - 4) % car.len()], light(back)),
    };
    (0..width).map(one).collect()
}

/// One square per agent. Working ones breathe, the others only glow.
pub fn agents(all: usize, busy: usize, frame: usize, width: usize) -> Cells {
    let most = width / 2;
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
        for (frame, w) in (0..40).flat_map(|f| [(f, WIDE), (f, 8)]) {
            for n in 0..=11 {
                let p = n as f32 * 10.0;
                assert_eq!(train(p, frame, w).len(), w);
                assert_eq!(level(p, White, w).len(), w);
                assert_eq!(agents(n * 2, n, frame, w).len(), w);
                assert_eq!(history(&vec![60; n * 8], 75, w).len(), w);
            }
            (0..5).for_each(|heat| assert_eq!(fuse(heat, w, frame).len(), w));
        }
    }
    #[test]
    fn every_job_shows_a_train() {
        let text = |p| train(p, 0, WIDE).iter().map(|c| c.ch).collect::<String>();
        assert!(text(0.0).starts_with("##>───"));
        assert!(text(50.0).contains("[••]-[##>──"), "{}", text(50.0));
    }
    #[test]
    fn only_readings_over_the_cap_are_red() {
        let red = |v| history(&[v; PAST], 75, WIDE).iter().filter(|c| c.ink.hue == Red).count();
        assert_eq!((red(75), red(90)), (0, WIDE));
    }
    #[test]
    fn the_chart_rises_and_old_readings_are_darker() {
        let chart = |v: u32| history(&[v; PAST], 75, WIDE);
        assert!(chart(90)[0].ink.light < chart(90)[WIDE - 1].ink.light);
        assert_eq!([0, 30, 60, 100].map(|v| chart(v)[0].ch), ['⣀', '⣤', '⣶', '⣿']);
        let new = history(&[100, 100], 75, WIDE);
        assert_eq!((new[0].ch, new[0].ink.light, new[WIDE - 1].ch), ('⣀', 0.14, '⣿'), "missing readings are a faint line");
    }
    #[test]
    fn brighter_ink_is_a_brighter_colour() {
        assert_eq!([0.0, 1.0].map(|l| ink(White, l).color(false)), [235, 255]);
        assert_eq!([0.0, 1.0].map(|l| ink(White, l).color(true)), [253, 233], "the other way round on a light terminal");
    }
}
