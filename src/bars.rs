//! Small animated bars, all the same width. Each takes a percentage and a frame
//! number, so a frame can be drawn once for `status` or many times for `top`.

pub const WIDTH: usize = 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    On,
    Off,
    Alarm,
}
use Ink::*;

pub type Cells = Vec<(char, Ink)>;
pub type Bar = fn(f32, usize) -> Cells;

/// Every job keeps one of these for as long as it lives.
pub const JOBS: &[Bar] = &[train, snake, zip, domino, mow, bricks];

fn at(percent: f32) -> usize {
    ((percent.clamp(0.0, 100.0) / 100.0) * WIDTH as f32).round() as usize
}

fn cells(f: impl Fn(usize) -> (char, Ink)) -> Cells {
    (0..WIDTH).map(f).collect()
}

/// Draws `head` so that it ends at the percentage, with `tail` behind it.
fn pulled(percent: f32, head: &str, tail: impl Fn(usize) -> char, ahead: impl Fn(usize) -> char) -> Cells {
    let (end, head): (usize, Vec<char>) = (at(percent), head.chars().collect());
    cells(|i| match end.checked_sub(i + 1) {
        None => (ahead(i), Off),
        Some(back) if back < head.len() => (head[head.len() - 1 - back], On),
        Some(back) => (tail(back - head.len()), On),
    })
}

/// Fills in steps of an eighth of a character. Anything past the cap is red.
pub fn smooth(percent: f32, cap: u32) -> Cells {
    let eighths = (percent.clamp(0.0, 100.0) / 100.0 * (WIDTH * 8) as f32).round() as usize;
    let cap = at(cap as f32).min(WIDTH - 1);
    cells(|i| {
        let ink = if i >= cap { Alarm } else { On };
        match eighths.saturating_sub(i * 8) {
            0 if i == cap => ('┊', On),
            0 => ('·', Off),
            n => (['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'][n.min(8) - 1], ink),
        }
    })
}

pub fn fade(percent: f32, _: usize) -> Cells {
    let end = at(percent);
    cells(|i| match end.checked_sub(i + 1) {
        None => ('·', Off),
        Some(back) => (['░', '▒', '▓', '█'][back.min(3)], On),
    })
}

/// A tank that fills up. The surface moves, the level is the number.
pub fn water(percent: f32, frame: usize) -> Cells {
    let t = frame as f32 * 0.12;
    cells(|i| {
        let x = i as f32;
        let wave = (x * 0.55 - t).sin() * 0.8 + (x * 0.23 + t * 0.6).sin() * 0.5;
        (level(percent / 100.0 * 8.0 + wave), On)
    })
}

fn level(height: f32) -> char {
    ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(height.round() as i32).clamp(1, 8) as usize - 1]
}

/// The latest readings, newest on the right.
pub fn history(past: &[u32], cap: u32) -> Cells {
    cells(|i| match (past.len() + i).checked_sub(WIDTH) {
        None => ('·', Off),
        Some(n) => (level(past[n] as f32 / 12.5), if past[n] > cap { Alarm } else { On }),
    })
}

/// One light per core, lit while that core is busy.
pub fn lights(cores: &[u32]) -> Cells {
    let gap = (WIDTH / cores.len().max(1)).max(1);
    cells(|i| match cores.get(i / gap) {
        Some(busy) if i % gap == gap - 1 => {
            if *busy >= 50 {
                ('●', On)
            } else {
                ('○', Off)
            }
        }
        _ => ('─', Off),
    })
}

/// Burns towards the bomb as macOS reports more heat, from 0 to 4.
pub fn fuse(heat: u64, frame: usize) -> Cells {
    if heat >= 4 {
        return format!("{:^WIDTH$}", if frame / 4 % 2 == 0 { "*  · boom ·  *" } else { "·  * boom *  ·" })
            .chars()
            .map(|c| (c, Alarm))
            .collect();
    }
    let spark = [0, 8, 16, 22][heat as usize];
    let ink = if heat >= 2 { Alarm } else { On };
    cells(|i| {
        if i == WIDTH - 1 {
            ('●', ink)
        } else if heat == 0 || i > spark {
            ('─', Off)
        } else if i == spark {
            (['+', 'x', '*'][frame / 2 % 3], ink)
        } else {
            (' ', Off)
        }
    })
}

fn train(percent: f32, frame: usize) -> Cells {
    let car: Vec<char> = if frame / 3 % 2 == 0 { "-]••[" } else { "-]oo[" }.chars().collect();
    pulled(percent, "[##>", |back| car[back % car.len()], |_| '─')
}

fn snake(percent: f32, frame: usize) -> Cells {
    pulled(percent, "@", |back| if (back + frame / 3) % 2 == 0 { '~' } else { '-' }, |i| if i % 3 == 2 { '•' } else { ' ' })
}

fn zip(percent: f32, _: usize) -> Cells {
    pulled(percent, "◆", |_| '╪', |_| ':')
}

fn domino(percent: f32, _: usize) -> Cells {
    pulled(percent, "//", |_| '_', |_| '|')
}

fn mow(percent: f32, frame: usize) -> Cells {
    pulled(percent, if frame / 3 % 2 == 0 { "\\o=o" } else { "'\\o=o" }, |_| '.', |_| '"')
}

/// The next brick slides in from the right.
fn bricks(percent: f32, frame: usize) -> Cells {
    let laid = at(percent) / 2 * 2;
    let room = (WIDTH - laid) / 2;
    let next = (room > 0 && percent >= 1.0).then(|| WIDTH - 2 - (frame / 2 % room.max(1)) * 2);
    cells(|i| match i {
        _ if i % 2 == 0 && (i < laid || Some(i) == next) => ('■', On),
        _ if i % 2 == 0 => ('·', Off),
        _ => (' ', Off),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bar_keeps_its_width() {
        for frame in 0..40 {
            for n in 0..=11 {
                let p = n as f32 * 10.0;
                for bar in JOBS.iter().chain(&[fade as Bar, water]) {
                    assert_eq!(bar(p, frame).len(), WIDTH);
                }
                assert_eq!(smooth(p, 75).len(), WIDTH);
            }
            for heat in 0..5 {
                assert_eq!(fuse(heat, frame).len(), WIDTH);
            }
        }
        for n in [0, 1, 8, 10, 14, 32] {
            assert_eq!(lights(&vec![60; n]).len(), WIDTH);
            assert_eq!(history(&vec![60; n], 75).len(), WIDTH);
        }
    }
    #[test]
    fn red_starts_at_the_cap() {
        let red = |p| smooth(p, 75).iter().filter(|c| c.1 == Alarm && c.0 == '█').count();
        assert_eq!((red(70.0), red(100.0)), (0, WIDTH - 20));
    }
}
