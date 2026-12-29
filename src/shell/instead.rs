//! What a page gets instead of something that is blocked, by the names that filter lists use for it.
//!
//! The scripts in `instead/` are written for Graviton, after what the makers of the real ones say about them. They
//! have the same interface, so that a page goes on, and do nothing.
use super::filters::{SCRIPT, STYLE};

const PIXEL: u8 = 1;
const EMPTY: u8 = 2;

macro_rules! script {
    ($f:literal) => {
        concat!(include_str!("instead/start.js"), include_str!(concat!("instead/", $f, ".js")), "})();\n")
    };
}
/// Scripts, by all their names.
const SCRIPTS: [(&str, &str); 14] = [
    (" google-ima.js google-ima3 google-ima ", script!("ima")),
    (" googletagservices_gpt.js googletagservices.com/gpt.js googletagservices-gpt ", script!("gpt")),
    (" googletagmanager_gtm.js googletagmanager.com/gtm.js googletagmanager-gtm google-analytics.com/analytics.js google-analytics_analytics.js google-analytics google-analytics.com/ga.js google-analytics_ga.js google-analytics-ga google-analytics.com/cx/api.js google-analytics_cx_api.js ", script!("analytics")),
    (" googlesyndication_adsbygoogle.js googlesyndication.com/adsbygoogle.js googlesyndication-adsbygoogle ", script!("adsense")),
    (" amazon_apstag.js amazon-apstag amazon-adsystem.com/aax2/amzn_ads.js amazon_ads.js ", script!("amazon")),
    (" fingerprint2.js fingerprint3.js ", script!("finger")),
    (" fuckadblock.js-3.2.0 nofab.js nobab2.js prevent-fab-3.2.0 ", script!("detector")),
    (" prebid-ads.js prebid-ads ads.js ", "var canRunAds = true, isAdBlockActive = false;\n"),
    (" doubleclick_instream_ad_status.js doubleclick.net/instream/ad_status.js ", "window.google_ad_status = 1;\n"),
    (" chartbeat.js static.chartbeat.com/chartbeat.js ", "window.pSUPERFLY = window.pSUPERFLY || { activity() { }, virtualPage() { } };\n"),
    (" popads.net.js popads.js popads-dummy.js ", "window.PopAds = window.PopAds || {}; window.popns = window.popns || {};\n"),
    (" scorecardresearch.com/beacon.js scorecardresearch_beacon.js ", "window.COMSCORE = { beacon() { }, purge() { window._comscore = []; } }; window.udm_ = window.udm_ || function () { };\n"),
    (" nitropay_ads.js ", "window.nitroAds = { loaded: true, createAd: () => Promise.resolve(null), addUserToken() { }, queue: [], siteId: 0 };\n"),
    (" outbrain-widget.js widgets.outbrain.com/outbrain.js ", "window.OB_releaseVer = ''; window.OBR = { extern: new Proxy({}, { get: (t, k) => typeof k === 'symbol' ? undefined : () => { } }) };\n"),
];
/// Everything else, with its kind and what is in it.
const OTHERS: [(&str, &str, &[u8]); 9] = [
    (" 2x2.png ", "image/gif", &picture(2, 2)),
    (" 3x2.png ", "image/gif", &picture(3, 2)),
    (" 32x32.png ", "image/gif", &picture(32, 32)),
    (" noopmp3-0.1s noop-0.1s.mp3 ", "audio/wav", &silence::<844>()),
    // Sound alone is a film for any player, and nobody has to know how to unpack it.
    (" noopmp4-1s noop-1s.mp4 ", "audio/wav", &silence::<8044>()),
    (" noopvast-2.0 noop-vast2.xml ", "text/xml", b"<VAST version=\"2.0\"></VAST>"),
    (" noopvast-3.0 noop-vast3.xml noopvast-4.0 noop-vast4.xml ", "text/xml", b"<VAST version=\"3.0\"></VAST>"),
    (" noopvmap-1.0 noop-vmap1.xml noop-vmap1.0.xml ", "text/xml", b"<vmap:VMAP xmlns:vmap=\"http://www.iab.net/videosuite/vmap\" version=\"1.0\"></vmap:VMAP>"),
    (" noopjson noop.json ", "application/json", b"{}"),
];

/// A transparent picture of this size: one pixel, on a surface that is larger.
const fn picture(w: u8, h: u8) -> [u8; 43] {
    let mut b = *b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\0\0\0!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    (b[6], b[8]) = (w, h);
    b
}
/// So much silence, with 8000 samples of one byte in a second and 44 bytes before them.
const fn silence<const N: usize>() -> [u8; N] {
    let head = *b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\0\0\0\0";
    let (mut b, mut i) = ([0x80; N], 0);
    while i < 44 {
        b[i] = head[i];
        i += 1;
    }
    let (all, data) = ((N as u32 - 8).to_le_bytes(), (N as u32 - 44).to_le_bytes());
    i = 0;
    while i < 4 {
        (b[4 + i], b[40 + i]) = (all[i], data[i]);
        i += 1;
    }
    b
}

/// The number of a stand-in, or 0 if there is none with this name. It may end in how important it is, as `:5`.
pub fn named(name: &str) -> u8 {
    let name = name.split_once(':').filter(|n| n.1.trim_start_matches('-').bytes().all(|c| c.is_ascii_digit())).map_or(name, |n| n.0);
    let is = |l: &str| !name.is_empty() && !name.contains(' ') && l.contains(&format!(" {name} "));
    if let Some(i) = SCRIPTS.iter().position(|s| is(s.0)) {
        return 3 + i as u8;
    }
    if let Some(i) = OTHERS.iter().position(|o| is(o.0)) {
        return (3 + SCRIPTS.len() + i) as u8;
    }
    if name.contains("gif") || name.contains("png") {
        return PIXEL;
    }
    if ["noop", "empty", "blank"].iter().any(|n| name.contains(n)) { EMPTY } else { 0 }
}

/// Kind and content of a stand-in, for a request of one of `types`.
pub fn get(no: u8, types: u16) -> (&'static str, &'static [u8]) {
    const DOT: &[u8] = &picture(1, 1);
    match no {
        PIXEL => ("image/gif", DOT),
        0 | EMPTY => (if types == SCRIPT { "text/javascript" } else if types == STYLE { "text/css" } else { "text/plain" }, b""),
        n => match SCRIPTS.get(n as usize - 3) {
            Some(s) => ("text/javascript", s.1.as_bytes()),
            None => OTHERS.get(n as usize - 3 - SCRIPTS.len()).map_or(("text/plain", b""), |o| (o.1, o.2)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_stand_ins() {
        let mime = |n: &str| get(named(n), SCRIPT).0;
        assert_eq!((named("google-ima.js"), named("google-ima.js:5"), named("googletagmanager_gtm.js:-1")), (3, 3, 5));
        assert_eq!((mime("noop-1s.mp4"), mime("32x32.png"), mime("1x1.gif"), mime("noopjs"), mime("noopvast-3.0")), ("audio/wav", "image/gif", "image/gif", "text/javascript", "text/xml"));
        assert_eq!((named("hd-main.js"), named(""), named(" "), named("none"), named("click2load.html")), (0, 0, 0, 0, 0));
        assert_eq!(get(named("32x32.png"), 0).1[6..10], [32, 0, 32, 0]);
        // Whatever a record says, there is an answer.
        assert!((0..=255).all(|n| !get(n, STYLE).0.is_empty()));
    }
    #[test]
    fn silence_is_sound() {
        let b = get(named("noopmp3-0.1s"), 0).1;
        assert_eq!((&b[..4], &b[8..16], b.len(), &b[40..44]), (&b"RIFF"[..], &b"WAVEfmt "[..], 844, &800u32.to_le_bytes()[..]));
    }
}
