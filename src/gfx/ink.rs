//! How strongly letters cover what is behind them. Screens do not show half a pixel of ink as half as bright, so thin
//! parts would look too weak in light letters and too strong in dark ones. What is behind is not known, and is taken
//! for the opposite of the letter's own colour.
use std::sync::OnceLock;

/// How much light the values of a screen stand for, and back.
fn light_of(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn value_of(l: f32) -> f32 {
    if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1. / 2.4) - 0.055 }
}

pub type Table = [u8; 256];

/// What becomes of each share of a pixel for a channel that is this bright.
pub fn table(light: u8) -> &'static Table {
    static ALL: OnceLock<[Table; 8]> = OnceLock::new();
    &ALL.get_or_init(|| std::array::from_fn(|i| made((i << 5 | i << 2 | i >> 1) as f32 / 255.)))[light as usize >> 5]
}

fn made(src: f32) -> Table {
    let dst = 1. - src;
    let (a, b) = (light_of(src), light_of(dst));
    std::array::from_fn(|i| {
        let c = i as f32 / 255.;
        // More for dark letters.
        let c = c + (1. - c) * b * c;
        let v = if (dst - src).abs() < 1. / 256. { c } else { (value_of(a * c + b * (1. - c)) - dst) / (src - dst) };
        (v * 255.).round() as u8
    })
}

/// How bright a colour is altogether.
pub fn light([r, g, b]: [u8; 3]) -> u8 {
    let l = |c: u8| light_of(c as f32 / 255.);
    (value_of(l(r) * 0.2126 + l(g) * 0.7152 + l(b) * 0.0722) * 255.).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_the_ends() {
        for l in 0..=255 {
            let t = table(l);
            assert!(t[0] == 0 && t[255] == 255 && t.is_sorted(), "{l}");
        }
        // As Chrome draws them: black letters and white ones.
        assert_eq!((table(0)[128], table(255)[128]), (119, 188));
        assert_eq!((light([0; 3]), light([255; 3]), light([90; 3])), (0, 255, 90));
    }
}
