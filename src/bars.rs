//! One bar for everything, so that the same picture always means the same thing.
//! White is in use, dots are free, ┊ is the limit, and red is past the limit.

pub const WIDTH: usize = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    On,
    Off,
    Alarm,
}
use Ink::*;

pub type Cells = Vec<(char, Ink)>;

/// Fills in steps of an eighth of a character.
pub fn meter(percent: f32, limit: Option<u32>) -> Cells {
    let eighths = (percent.clamp(0.0, 100.0) / 100.0 * (WIDTH * 8) as f32).round() as usize;
    let limit = limit.map_or(WIDTH, |l| (l as usize * WIDTH + 50) / 100);
    (0..WIDTH)
        .map(|i| match eighths.saturating_sub(i * 8) {
            0 if i == limit => ('┊', On),
            0 => ('·', Off),
            n => (['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'][n.min(8) - 1], if i >= limit { Alarm } else { On }),
        })
        .collect()
}

/// The latest readings, newest on the right.
pub fn history(past: &[u32], limit: u32) -> Cells {
    let level = |n: u32| ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][(n as usize * 8 / 100).min(7)];
    (0..WIDTH)
        .map(|i| match (past.len() + i).checked_sub(WIDTH) {
            None => ('·', Off),
            Some(n) => (level(past[n]), if past[n] > limit { Alarm } else { On }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bar_keeps_its_width() {
        for p in 0..=120 {
            assert_eq!(meter(p as f32, Some(75)).len(), WIDTH);
            assert_eq!(meter(p as f32, None).len(), WIDTH);
        }
        for n in [0, 1, 26, 40] {
            assert_eq!(history(&vec![60; n], 75).len(), WIDTH);
        }
    }
    #[test]
    fn red_starts_at_the_limit() {
        let red = |p, limit| meter(p, limit).iter().filter(|c| c.1 == Alarm).count();
        assert_eq!((red(75.0, Some(75)), red(100.0, Some(75)), red(100.0, None)), (0, WIDTH - 17, 0));
    }
}
