//! `graviton --headless`: loads a page without a window, for screenshots and tests.
use crate::gfx::{image, Bitmap};
use crate::page::input::{Key, Mods, Mouse, MouseKind};
use crate::page::tab::{spawn, Config};
use crate::page::{Cmd, Look, Out};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HELP: &str = "  --headless URL           load a page without a window
  --screenshot FILE.png    save what it looks like
  --size WxH               viewport size (1280x900)
  --scale N                device pixels per CSS pixel
  --wait MS                extra time after the load event (1500)
  --timeout MS             give up waiting for the load event (25000)
  --dark                   prefer dark colours; --force-dark also darkens pages without a dark design
  --do ACTION              repeatable, runs in order after loading:
                           click:X,Y  move:X,Y  scroll:X,Y,DY  type:TEXT  key:NAME
                           wait:MS  eval:JS  shot:FILE.png  size:WxH  go:N  open:URL";

pub fn run(a: &[String], start: crate::shell::Start) -> i32 {
    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let num = |k: &str, d: u64| val(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let size = |s: &str| s.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)));
    let (w, h) = val("--size").and_then(|s| size(&s)).unwrap_or((1280., 900.));
    let scale = val("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.);
    let Some(url) = val("--headless") else {
        eprintln!("--headless needs an address");
        return 2;
    };
    let url = if url.contains(':') { url } else { format!("file://{}", std::fs::canonicalize(&url).map_or(url.clone(), |p| p.display().to_string())) };
    if start.locked {
        // It opens and saves what the command line names, and has nothing to do with the user's profile.
        let folder = |f: &str| Some(std::path::absolute(f).ok()?.parent()?.to_path_buf());
        let files = std::iter::once(url.as_str()).chain(a.iter().filter_map(|x| x.strip_prefix("open:")));
        let read = files.filter_map(|u| folder(u.strip_prefix("file://")?)).chain(start.allow).collect();
        let shots = val("--screenshot").into_iter().chain(a.iter().filter_map(|x| x.strip_prefix("shot:").map(String::from)));
        let own = val("--profile").map(std::path::PathBuf::from).into_iter().inspect(|d| drop(std::fs::create_dir_all(d)));
        crate::lock::lock(&crate::lock::Rooms { write: shots.filter_map(|f| folder(&f)).chain(own).chain(crate::net::tape::dir()).collect(), read });
    }
    if let Some(d) = val("--profile") {
        crate::net::net().cache.open(std::path::Path::new(&d).join("cache"));
    }
    let (tx, rx) = channel();
    let quiet = a.iter().any(|x| x == "--quiet");
    let t0 = Instant::now();
    let sink = move |o: Out| {
        let _ = tx.send(o);
    };
    let dark = a.iter().any(|x| x == "--force-dark");
    let tab = spawn(Config { w, h, scale, look: Look { dark: dark || a.iter().any(|x| x == "--dark"), force: dark, ..Default::default() }, visible: true, screen: (w, h), privileged: false, headless: true, within: None, around: (0, 0), sessions: Default::default() }, Arc::new(sink));
    tab.send(Cmd::Navigate(url));
    let (mut last, mut loading, mut crashed): (Option<Arc<Bitmap>>, bool, bool) = (None, true, false);
    // Handles output until `end`, or until the page has loaded when `load` is set.
    let mut pump = |end: Instant, load: bool, last: &mut Option<Arc<Bitmap>>| {
        loop {
            if load && !loading {
                return;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            let Ok(o) = rx.recv_timeout(left) else { return };
            let say = |s: String| {
                if !quiet {
                    eprintln!("[{:6.2}] {s}", t0.elapsed().as_secs_f32());
                }
            };
            match o {
                Out::Frame(f) => {
                    if last.is_none() {
                        say("painted".into());
                    }
                    f.apply(last.get_or_insert_default());
                }
                Out::Loading(on) => {
                    loading = on;
                    say(format!("loading: {on}"));
                }
                Out::Console(l, t) if l == "eval" => {
                    println!("{t}");
                    return;
                }
                Out::Console(l, t) => say(format!("{l}: {t}")),
                Out::Url(u) => say(format!("url: {u}")),
                Out::Title(t) => say(format!("title: {t}")),
                Out::OpenTab { url, .. } => say(format!("open tab: {url}")),
                Out::Report(t) => println!("{t}"),
                Out::Advise(t) => say(format!("advise: {t}")),
                Out::Notify(t) => say(format!("notify: {t}")),
                Out::Copy(t) => say(format!("copy: {t}")),
                Out::Status(t) if !t.is_empty() => say(format!("link: {t}")),
                Out::Download { url, name, .. } => say(format!("download: {name} from {url}")),
                Out::Crashed(e) => {
                    say(format!("CRASHED: {e}"));
                    crashed = true;
                    return;
                }
                _ => {}
            }
        }
    };
    let ms = Duration::from_millis;
    pump(Instant::now() + ms(num("--timeout", 25000)), true, &mut last);
    pump(Instant::now() + ms(num("--wait", 1500)), false, &mut last);
    let save = |f: &str, b: &Option<Arc<Bitmap>>| match b {
        Some(b) => std::fs::write(f, image::encode_png(b)).map_err(|e| eprintln!("{f}: {e}")).is_ok(),
        None => {
            eprintln!("nothing was painted");
            false
        }
    };
    let mut ok = true;
    for (i, x) in a.iter().enumerate() {
        if x != "--do" {
            continue;
        }
        let Some((kind, arg)) = a.get(i + 1).and_then(|x| x.split_once(':')) else { continue };
        let n: Vec<f32> = arg.split(',').filter_map(|v| v.parse().ok()).collect();
        let at = |i: usize| n.get(i).copied().unwrap_or(0.);
        let mouse = |kind| tab.send(Cmd::Mouse(Mouse { kind, x: at(0), y: at(1), button: 0, mods: Mods::default() }));
        let press = |key: String, code: String| {
            for down in [true, false] {
                tab.send(Cmd::Key(Key { down, key: key.clone(), code: code.clone(), ..Default::default() }));
            }
        };
        let mut settle = 400;
        match kind {
            "move" => mouse(MouseKind::Move),
            "click" => {
                mouse(MouseKind::Move);
                mouse(MouseKind::Down);
                mouse(MouseKind::Up);
            }
            "scroll" => tab.send(Cmd::Wheel { x: at(0), y: at(1), dx: 0., dy: at(2), mods: Mods::default(), smooth: true }),
            "type" => arg.chars().for_each(|c| press(c.to_string(), String::new())),
            "key" => press(arg.into(), arg.into()),
            "wait" => settle = arg.parse().unwrap_or(500),
            // Returns as soon as the answer is there.
            "eval" => {
                tab.send(Cmd::Eval(arg.into()));
                settle = 20000;
            }
            "verify" => tab.send(Cmd::Verify),
            "report" => tab.send(Cmd::Report),
            "go" => tab.send(Cmd::Go(arg.parse().unwrap_or(0))),
            "open" => tab.send(Cmd::Navigate(arg.into())),
            "size" => {
                if let Some((w, h)) = size(arg) {
                    tab.send(Cmd::Resize { w, h, scale });
                }
            }
            "shot" => {
                ok &= save(arg, &last);
                settle = 0;
            }
            _ => eprintln!("unknown action {kind}"),
        }
        pump(Instant::now() + ms(settle), false, &mut last);
    }
    if let Some(f) = val("--screenshot") {
        ok &= save(&f, &last);
    }
    if a.iter().any(|x| x == "--mem") {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        s.lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM") || l.starts_with("RssAnon")).for_each(|l| eprintln!("{l}"));
    }
    if ok && !crashed { 0 } else { 1 }
}
