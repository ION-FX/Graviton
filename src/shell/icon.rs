// The logo: a heavy body, and an orbit whose light it bends. Also for the build script, which puts it into the program
// for Windows. tools/linux/graviton.svg and graviton-small.svg have the same shapes, for packages.

const DARK: [u32; 3] = [11, 15, 24];
const LIGHT: [u32; 3] = [233, 237, 245];
const BLUE: [u32; 3] = [122, 162, 255];

/// `n * n` pixels, each with alpha, red, green and blue.
pub fn icon(n: u32) -> Vec<u32> {
    // Each pixel is the average of so many points in both directions.
    const S: u32 = 8;
    let from_middle = |x: u32, p: u32| ((x as f32 + (p as f32 + 0.5) / S as f32 - n as f32 / 2.) * 512. / n as f32).abs();
    let pixel = |x: u32, y: u32| {
        let (mut inside, mut sum) = (0, [0; 3]);
        for i in 0..S * S {
            if let Some(c) = colour(from_middle(x, i % S), from_middle(y, i / S), n < 32) {
                inside += 1;
                sum = std::array::from_fn(|k| sum[k] + c[k]);
            }
        }
        sum.iter().fold(inside * 255 / (S * S), |v, c| v << 8 | (c + inside / 2) / inside.max(1))
    };
    // All four quarters are the same, only mirrored.
    let m = n - n / 2;
    let quarter: Vec<u32> = (0..m * m).map(|i| pixel(n / 2 + i % m, n / 2 + i / m)).collect();
    let at = |x: u32| x.max(n - 1 - x) - n / 2;
    (0..n * n).map(|i| quarter[(at(i / n) * m + at(i % n)) as usize]).collect()
}

/// What is so far to the side of the middle, and so far above or below it, in a logo that is 512 wide. The small one has
/// fewer and thicker shapes, as the others would be thinner than a pixel.
fn colour(x: f32, y: f32, small: bool) -> Option<[u32; 3]> {
    let r = x.hypot(y);
    let (ring, hole, body, orbit, long) = if small { (186., 148., 110., 30., 240.) } else { (170., 136., 113., 15.5, 214.) };
    // The ring runs out into a point on both sides. This is how far that reaches at this height.
    let point = match y {
        _ if small => 242. - 1.8 * y,
        ..23. => curve(y, [(177., 23.), (204., 13.), (231., 0.)]),
        ..36. => curve(y, [(166.145, 36.), (169.2, 26.2), (177., 23.)]),
        _ => 0.,
    };
    // The hole in the ring does too, behind the orbit.
    let hole = r < hole || !small && y < 21.5 && x < 193. - 2.7307 * y;
    match () {
        _ if r >= 250. => None,
        _ if y < orbit * (1. - (x / long).powi(2)) => Some(LIGHT),
        _ if r < body => Some(BLUE),
        _ if !hole && (r < ring || x < point) => Some(LIGHT),
        _ => Some(DARK),
    }
}

/// How far to the side a curve is at a height: a quadratic one that goes down from its first point to its last.
fn curve(y: f32, p: [(f32, f32); 3]) -> f32 {
    let (a, b, c) = (p[0].1 - 2. * p[1].1 + p[2].1, 2. * (p[0].1 - p[1].1), p[0].1 - y);
    let t = 2. * c / (b + (b * b - 4. * a * c).sqrt());
    (1. - t).powi(2) * p[0].0 + 2. * t * (1. - t) * p[1].0 + t * t * p[2].0
}

#[test]
fn the_logo() {
    for n in [16, 24, 32, 33, 64, 256] {
        let v = icon(n);
        let at = |x: u32, y: u32| v[(y * n + x) as usize];
        for i in 0..n * n {
            let (x, y) = (i % n, i / n);
            assert!(at(x, y) == at(n - 1 - x, y) && at(x, y) == at(x, n - 1 - y), "{n}: {x} {y}");
        }
        assert_eq!(at(0, 0) >> 24, 0);
        let rgb = |c: [u32; 3]| c.iter().fold(255, |v, c| v << 8 | c);
        // The orbit in front of the body, the body above it, the ring, and the badge around that.
        for (up, want) in [(0.01, LIGHT), (0.29, BLUE), (0.65, LIGHT), (0.86, DARK)] {
            if n >= 64 {
                assert_eq!(at(n / 2, ((1. - up) * n as f32 / 2.) as u32), rgb(want), "{n}: {up}");
            }
        }
    }
}
