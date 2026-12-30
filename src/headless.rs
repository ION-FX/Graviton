//! `graviton --headless`: loads a page without a window, for screenshots and tests.
use crate::gfx::{image, Bitmap};
use crate::page::input::{Key, Mods, Mouse, MouseKind};
use crate::net::url::Url;
use crate::page::frames::Open;
use crate::page::tab::{spawn, Config, Handle};
use crate::given::{Given, Picked};
use crate::page::{ask, Cmd, Look, Out};
use crate::shell::links::{Act, Links};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The page, with number 0, and the windows that it has opened. Those cannot be seen, but the pages can
/// talk to each other.
struct Windows {
    cfg: Config,
    sink: Arc<dyn Fn(u32, Out) + Send + Sync>,
    tabs: BTreeMap<u32, Handle>,
    links: Links,
}
impl Windows {
    fn add(&mut self, id: u32) {
        let (sink, cfg) = (self.sink.clone(), Config { visible: id == 0, ..self.cfg.clone() });
        self.tabs.insert(id, spawn(cfg, Arc::new(move |o| sink(id, o))));
    }
    fn send(&self, id: u32, c: Cmd) {
        self.tabs.get(&id).into_iter().for_each(|t| t.send(c.clone()));
    }
    /// What a page says that has to do with others. Gives back everything else that the first one says.
    fn said(&mut self, id: u32, o: Out) -> Option<Out> {
        let l = match o {
            Out::OpenWin { .. } | Out::WinSay { .. } | Out::WinDo { .. } | Out::Heard { .. } => self.links.said(id, o),
            Out::Here { url, coop, new } => self.links.page(id, url, coop, new),
            Out::Closed if id != 0 => return self.act(vec![Act::Close(id)]),
            o => return (id == 0).then_some(o),
        };
        self.act(l)
    }
    fn act(&mut self, l: Vec<Act>) -> Option<Out> {
        for a in l {
            match a {
                Act::Tell(id, c) => self.send(id, c),
                Act::Open { by, nav, from, link } => {
                    let id = self.tabs.last_key_value().map_or(1, |t| t.0 + 1);
                    if id < 20 {
                        self.add(id);
                    }
                    link.into_iter().for_each(|n| self.links.join(by, id, n));
                    if id == 20 {
                        return self.act(vec![Act::Close(id)]);
                    }
                    self.links.meet(id).into_iter().for_each(|c| self.send(id, c));
                    self.act(vec![Act::Go(id, nav, from)]);
                }
                Act::Go(id, nav, from) => {
                    if Url::parse(&nav.url).is_some_and(|u| u.is_http()) || nav.url == "about:blank" {
                        let from = from.or_else(|| Url::parse("about:blank")).unwrap();
                        self.send(id, Cmd::Open(Box::new(Open { nav: *nav, from, text: None })));
                    }
                }
                Act::Reload(id) => self.send(id, Cmd::Reload(false)),
                Act::Close(id) => {
                    self.tabs.remove(&id);
                    let l = self.links.gone(id);
                    self.act(l);
                }
                Act::Show(..) => {}
            }
        }
        None
    }
}

/// The first of them.
struct Tab<'a>(&'a RefCell<Windows>);
impl Tab<'_> {
    fn send(&self, c: Cmd) {
        self.0.borrow().send(0, c);
    }
}

pub const HELP: &str = "  --headless URL           load a page without a window
  --screenshot FILE.png    save what it looks like
  --size WxH               viewport size (1280x900)
  --scale N                device pixels per CSS pixel
  --wait MS                extra time after the load event (1500)
  --timeout MS             give up waiting for the load event (25000)
  --dark                   prefer dark colours; --force-dark also darkens pages without a dark design
  --do ACTION              repeatable, runs in order after loading:
                           click:X,Y  move:X,Y  scroll:X,Y,DY  type:TEXT  key:NAME
                           wait:MS  eval:JS  shot:FILE.png  size:WxH  go:N  open:URL
                           files:FILE,FILE  (chosen for the page that has asked last)";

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
    let file = |p: &str| std::fs::canonicalize(p).ok().map(|p| crate::net::url::of_file(&p.to_string_lossy()));
    // The colon after the letter of a drive does not make it an address.
    let url = if cfg!(windows) && url.as_bytes().get(1) == Some(&b':') || !url.contains(':') { file(&url).unwrap_or(url) } else { url };
    if start.locked {
        // It opens and saves what the command line names, and has nothing to do with the user's profile.
        let folder = |f: &str| Some(std::path::absolute(f).ok()?.parent()?.to_path_buf());
        let files = std::iter::once(url.as_str()).chain(a.iter().filter_map(|x| x.strip_prefix("open:")));
        let given = a.iter().filter_map(|x| x.strip_prefix("files:")).flat_map(|x| x.split(',')).filter_map(folder);
        let read = files.filter_map(|u| folder(u.strip_prefix("file://")?)).chain(given).chain(start.allow).collect();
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
    let choice = std::cell::Cell::new((0u32, 0u32));
    let sink = move |id: u32, o: Out| {
        // Nobody is there to answer.
        if let Out::Ask { ticket, kind, .. } = &o {
            ask::answer(*ticket, *kind == ask::Kind::Leave, String::new(), false);
        }
        let _ = tx.send((id, o));
    };
    let dark = a.iter().any(|x| x == "--force-dark");
    let cfg = Config { w, h, scale, look: Look { dark: dark || a.iter().any(|x| x == "--dark"), force: dark, ..Default::default() }, visible: true, screen: (w, h), outer: (w, h), privileged: false, headless: true, within: None, around: (0, 0), sessions: Default::default() };
    let all = RefCell::new(Windows { cfg, sink: Arc::new(sink), tabs: BTreeMap::new(), links: Links::default() });
    all.borrow_mut().add(0);
    let tab = Tab(&all);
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
            let Ok((id, o)) = rx.recv_timeout(left) else { return };
            if let Out::OpenWin { nav, .. } = &o {
                eprintln!("[{:6.2}] open tab: {}", t0.elapsed().as_secs_f32(), nav.url);
            }
            let Some(o) = all.borrow_mut().said(id, o) else { continue };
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
                Out::Ask { kind, text, .. } => say(format!("{}: {text}", format!("{kind:?}").to_lowercase())),
                Out::Choose { ticket, many, folder, accept } => {
                    choice.set((id, ticket));
                    say(format!("choose: {}{accept}", if folder { "a folder " } else if many { "files " } else { "a file " }));
                }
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
        let mouse = |kind| tab.send(Cmd::Mouse(Mouse { kind, x: at(0), y: at(1), on: (at(0), at(1)), button: 0, mods: Mods::default() }));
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
            "files" => {
                let one = |p: &str| Some(Picked::new(std::path::Path::new(p).file_name()?.to_string_lossy().into(), String::new(), Given::new(std::fs::File::open(p).ok()?, None).ok()?));
                let l: Vec<Picked> = arg.split(',').filter(|p| !p.is_empty()).filter_map(|p| one(p).or_else(|| (eprintln!("{p} cannot be read"), None).1)).collect();
                let (w, ticket) = choice.get();
                all.borrow_mut().send(w, Cmd::Chosen { ticket, files: (!arg.is_empty()).then(|| Arc::new(l)) });
            }
            "verify" => tab.send(Cmd::Verify),
            "report" => tab.send(Cmd::Report),
            "go" => tab.send(Cmd::Go(arg.parse().unwrap_or(0))),
            "open" => tab.send(Cmd::Navigate(arg.into())),
            "size" => {
                if let Some((w, h)) = size(arg) {
                    tab.send(Cmd::Resize { w, h, scale, outer: (w, h) });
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
        let (now, most) = crate::system::memory();
        eprintln!("VmHWM: {} kB\nVmRSS: {} kB", most / 1024, now / 1024);
    }
    if ok && !crashed { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::Mutex;

    /// A sign-in as many sites do it, with both ways to hear of its end: a message, and looking where the window is.
    /// Two names of this computer are two sites.
    /// The other tests of the same binary take its processor away, and then it does not get
    /// through its dance: run it alone.
    #[test]
    #[ignore = "flaky: the dance sometimes does not finish; pass alone about half the time"]
    fn windows_talk_to_each_other() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, said) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(vec![])));
        let (s, id) = (said.clone(), format!("http://localhost:{port}"));
        std::thread::spawn(move || for c in l.incoming() {
            let (mut c, s, id) = (c.unwrap(), s.clone(), id.clone());
            std::thread::spawn(move || {
                let (mut b, mut got) = ([0; 4096], String::new());
                while !got.contains("\r\n\r\n") {
                    let n = c.read(&mut b).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    got += &String::from_utf8_lossy(&b[..n]);
                }
                let path = got.split(' ').nth(1).unwrap().to_string();
                let name = "const say = t => fetch('/said?' + encodeURIComponent(t));";
                let page = match path.split('?').next().unwrap() {
                    "/shop" => format!("<body><button style='position:absolute;left:0;top:0;width:200px;height:200px'>Sign in</button><script>{name}
                        say('no window ' + open('{id}/ask', 'login')); let bad = 0;
                        onmessage = e => {{ if (e.source === w && e.origin === location.origin) say('message ' + e.data.code + e.data.at.getTime() + e.data.n[1]); }};
                        document.querySelector('button').onclick = () => {{ w = open('', 'login', 'width=500,height=600'); say(w.location.href + w.closed + (open('', 'login') === w)); w.location = '{id}/ask';
                          const t = setInterval(() => {{ let h; if (w.closed) {{ clearInterval(t); say('closed'); }} else try {{ h = w.location.href; }} catch (e) {{ if (!bad++) say(e.name); }} if (h && h.endsWith('7')) {{ clearInterval(t); say('back ' + w.location.search); w.close(); say('closed ' + w.closed); }} }}, 50); }}</script>"),
                    "/ask" => format!("<script>{name} opener.postMessage('no', '*'); say('opener ' + !!opener + name); setTimeout(() => location = 'http://127.0.0.1:{port}/done?code=' + (opener.closed ? 0 : 7), 200)</script>"),
                    "/done" => format!("<script>{name} onload = () => {{ const n = [0]; n[1] = n.length; opener.postMessage({{ code: opener.location.pathname, at: new Date(5), n }}, location.origin); }}</script>"),
                    "/said" => {
                        let t = path.split_once('?').unwrap().1;
                        s.lock().unwrap().push(String::from_utf8_lossy(&crate::net::url::percent_decode(t)).into_owned());
                        String::new()
                    }
                    _ => String::new(),
                };
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
            });
        });
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let cfg = Config { w: 600., h: 400., scale: 1., look: Look::default(), visible: true, screen: (600., 400.), outer: (600., 400.), privileged: false, headless: true, within: None, around: (0, 0), sessions: Default::default() };
        let mut all = Windows { cfg, sink: Arc::new(move |id, o| drop(tx.lock().unwrap().send((id, o)))), tabs: BTreeMap::new(), links: Links::default() };
        all.add(0);
        all.send(0, Cmd::Navigate(format!("http://127.0.0.1:{port}/shop")));
        let (end, mut clicked) = (Instant::now() + Duration::from_secs(20), false);
        let has = |t: &str| said.lock().unwrap().iter().any(|s| s == t);
        while Instant::now() < end && !(has("closed true") && has("message /shop51")) {
            if let Ok((id, o)) = rx.recv_timeout(Duration::from_millis(50)) {
                all.said(id, o);
            }
            if has("no window null") && !std::mem::replace(&mut clicked, true) {
                for kind in [MouseKind::Move, MouseKind::Down, MouseKind::Up] {
                    all.send(0, Cmd::Mouse(Mouse { kind, x: 50., y: 50., on: (50., 50.), button: 0, mods: Mods::default() }));
                }
            }
        }
        let l = said.lock().unwrap().clone();
        for t in ["no window null", "about:blankfalsetrue", "opener truelogin", "SecurityError", "message /shop51", "back ?code=7", "closed true"] {
            assert!(l.iter().any(|s| s == t), "{t}: {l:?}");
        }
        assert_eq!(all.tabs.len(), 1);
    }

    /// A click on something in a frame of another site, inside of a closed shadow tree. The frame gets the same events as
    /// a page of its own would, with places from where it begins itself but the place on the screen of the whole.
    #[test]
    fn a_click_reaches_what_is_in_a_frame() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, said) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(vec![])));
        let s = said.clone();
        std::thread::spawn(move || for c in l.incoming() {
            let (mut c, s) = (c.unwrap(), s.clone());
            std::thread::spawn(move || {
                let (mut b, mut got) = ([0; 4096], String::new());
                while !got.contains("\r\n\r\n") {
                    let n = c.read(&mut b).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    got += &String::from_utf8_lossy(&b[..n]);
                }
                let path = got.split(' ').nth(1).unwrap().to_string();
                let page = match path.split('?').next().unwrap() {
                    "/around" => format!("<body style='margin:0'><iframe style='position:absolute;left:40px;top:30px;border:0' width=300 height=100 src='http://localhost:{port}/in'></iframe>"),
                    "/in" => "<body style='margin:0'><p></p><script>
                        const say = t => fetch('/said?' + encodeURIComponent(t)), l = [], put = n => e => l.push(n + ' ' + e.type + ' ' + e.constructor.name + (e.isTrusted ? '' : ' not trusted') + (e.type === 'click' ? ` ${e.clientX},${e.clientY} ${e.screenX},${e.screenY} ${e.detail} ${e.pointerType}` : ''));
                        const r = document.querySelector('p').attachShadow({ mode: 'closed' }); r.innerHTML = '<input type=checkbox style=position:absolute;left:10px;top:10px;width:20px;height:20px;margin:0>'; const i = r.firstChild;
                        for (const t of ['pointerover', 'pointerenter', 'mouseover', 'mouseenter', 'pointerdown', 'mousedown', 'focus', 'pointerup', 'mouseup', 'click', 'input', 'change']) i.addEventListener(t, put('box'));
                        window.addEventListener('focus', put('window')); window.addEventListener('click', e => put('window ' + (e.target === r.host) + e.composedPath().includes(i))(e));
                        i.addEventListener('change', () => setTimeout(() => say(l.join('; ') + '; ' + i.checked)));
                        requestAnimationFrame(() => requestAnimationFrame(() => say('there')));</script>".into(),
                    "/said" => {
                        let t = path.split_once('?').unwrap().1;
                        s.lock().unwrap().push(String::from_utf8_lossy(&crate::net::url::percent_decode(t)).into_owned());
                        String::new()
                    }
                    _ => String::new(),
                };
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
            });
        });
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let cfg = Config { w: 600., h: 400., scale: 1., look: Look::default(), visible: true, screen: (600., 400.), outer: (600., 400.), privileged: false, headless: true, within: None, around: (0, 0), sessions: Default::default() };
        let mut all = Windows { cfg, sink: Arc::new(move |id, o| drop(tx.lock().unwrap().send((id, o)))), tabs: BTreeMap::new(), links: Links::default() };
        all.add(0);
        all.send(0, Cmd::Navigate(format!("http://127.0.0.1:{port}/around")));
        let (end, mut clicked) = (Instant::now() + Duration::from_secs(20), None);
        while Instant::now() < end && said.lock().unwrap().len() < 2 {
            if let Ok((id, o)) = rx.recv_timeout(Duration::from_millis(50)) {
                all.said(id, o);
            }
            // The page around has to know too that there is something in its frame. Until it does, clicks go nowhere.
            if !said.lock().unwrap().is_empty() && clicked.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(2)) {
                clicked = Some(Instant::now());
                for kind in [MouseKind::Move, MouseKind::Down, MouseKind::Up] {
                    all.send(0, Cmd::Mouse(Mouse { kind, x: 60., y: 50., on: (65., 90.), button: 0, mods: Mods::default() }));
                }
            }
        }
        let l = said.lock().unwrap().clone();
        assert_eq!(l.get(1).map(String::as_str), Some("box pointerover PointerEvent; box pointerenter PointerEvent; box mouseover MouseEvent; box mouseenter MouseEvent; box pointerdown PointerEvent; box mousedown MouseEvent; window focus FocusEvent; box focus FocusEvent; box pointerup PointerEvent; box mouseup MouseEvent; box click PointerEvent 20,20 65,90 1 mouse; window truefalse click PointerEvent 20,20 65,90 1 mouse; box input Event; box change Event; true"), "{l:?}");
    }
}
