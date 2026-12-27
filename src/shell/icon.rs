// The logo: a body and its orbit. Also for the build script, which puts it into the program for Windows.

/// `n * n` pixels, each with alpha, red, green and blue.
pub fn icon(n: u32) -> Vec<u32> {
    let mut v = Vec::with_capacity((n * n) as usize);
    let c = n as f32 / 2.;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = ((x as f32 + 0.5 - c) / c, (y as f32 + 0.5 - c) / c);
            let r = (dx * dx + dy * dy).sqrt();
            let (s, k) = (0.42f32.sin(), 0.42f32.cos());
            let (u, w) = (dx * k - dy * s, dx * s + dy * k);
            let ring = ((u / 0.84).powi(2) + (w / 0.34).powi(2)).sqrt();
            // How much of the pixel is inside of a shape whose edge is so far away.
            let soft = |d: f32| (0.5 - d * c).clamp(0., 1.);
            let mut p = [11., 15., 24.];
            for (a, over) in [(soft((ring - 1.).abs() * 0.4 - 0.035), [233., 237., 245.]), (soft(r - 0.26), [122., 162., 255.])] {
                p = std::array::from_fn(|i| p[i] + (over[i] - p[i]) * a);
            }
            v.push(p.iter().fold((soft(r - 0.98) * 255.) as u32, |v, c| v << 8 | *c as u32));
        }
    }
    v
}
