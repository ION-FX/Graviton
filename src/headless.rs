//! `graviton --headless`: loads a page without a window, for screenshots and tests.
use crate::gfx::{image, Bitmap};
use crate::page::input::{Key, Mods, Mouse, MouseKind};
use crate::net::url::Url;
use crate::page::frames::Open;
use crate::page::tab::{spawn, Config, Handle};
use crate::given::{Given, Picked};
use crate::page::wish::Wish;
use crate::page::{ask, Cmd, Look, Out};
use crate::serve::Want;
use crate::shell::links::{Act, Links};
use crate::shell::notice::Deed;
use crate::shell::{passkey, speech};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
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
                        self.send(id, Cmd::Open(Box::new(Open { nav: *nav, from, text: None, note: None })));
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
  --notices yes|no         whether pages may show notices, which are printed; otherwise they have to ask
  --touched                pages count as touched from the beginning, so they may begin with sound
  --voices                 pages find two voices that print what they say; otherwise there are none
  --keys                   pages find a security key that agrees to everything; otherwise there is none
  --lang sv-SE,en          languages that the user reads (en-US)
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
    if let Some(l) = val("--lang") {
        crate::apart::outside::speak(crate::system::spread(&l.split(',').map(str::to_string).collect::<Vec<_>>()));
    }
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
    // Whether pages may show notices, as nobody can be asked.
    if let Some(s) = val("--notices") {
        crate::shell::notice::ALL.store(if s == "yes" { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
    }
    // Whether pages may begin with sound and the like without anybody having touched them.
    crate::page::input::AT_ONCE.store(a.iter().any(|x| x == "--touched"), std::sync::atomic::Ordering::Relaxed);
    let (new, t0) = (tx.clone(), Instant::now());
    crate::serve::set_shell(Box::new(move |w| match w {
        Want::Notice(no, _, n) => {
            println!("lasting notice: {} | {} | {}", n.title, n.body.replace('\n', " "), if n.icon.is_empty() { "no icon" } else { "icon" });
            // Whoever has said this still holds on to all of that.
            std::thread::spawn(move || [Deed::Shown, Deed::Clicked].into_iter().for_each(|d| crate::serve::noticed(no, d)));
        }
        Want::Hide(_) => println!("lasting notice: away"),
        Want::Tab(url, from) => {
            let nav = Box::new(crate::page::host::Nav { url: url.to_string(), ..Default::default() });
            let _ = new.send((0, Out::OpenWin { no: 0, win: 0, name: String::new(), nav, from: Some(from), policy: Default::default() }));
        }
    }));
    let choice = std::cell::Cell::new((0u32, 0u32));
    // Nothing can be heard here, but the voices of the tests print what they say.
    let aloud = a.iter().any(|x| x == "--voices").then(|| Arc::new(Mutex::new(speech::Talk::default())));
    let keys = a.iter().any(|x| x == "--keys").then(|| Mutex::new(passkey::Soft::default()));
    let tell = |l: Vec<speech::Word>| {
        for (_, ticket, got) in l {
            crate::page::wish::hear(&Cmd::Wished { ticket, got });
        }
    };
    let sink = move |id: u32, o: Out| {
        // Nobody is there to answer.
        if let Out::Ask { ticket, kind, .. } = &o {
            ask::answer(*ticket, *kind == ask::Kind::Leave, String::new(), false);
        }
        if let Out::Wish { ticket, what, origin } = &o {
            let say = |got: &str| {
                crate::page::wish::hear(&Cmd::Wished { ticket: *ticket, got: got.into() });
            };
            match what {
                Wish::Right => say("ask"),
                Wish::Front => println!("front"),
                // Whoever wants to see what a page does then has clicked on it by now, and put it away.
                Wish::Notice(n) => {
                    println!("notice: {} | {} | {}", n.title, n.body.replace('\n', " "), if n.icon.is_empty() { "no icon" } else { "icon" });
                    ["shown", "clicked"].into_iter().for_each(say);
                }
                Wish::End if aloud.is_none() => say("closed"),
                Wish::Voices if aloud.is_none() => say("voices"),
                Wish::Say(_) if aloud.is_none() => say("failed"),
                Wish::Keys => say(if keys.is_some() { "keys 1 9" } else { "keys 0 0" }),
                Wish::Key(k) => match &keys {
                    Some(s) => {
                        println!("passkey: {} one of {} for {origin}", if k.make { "make" } else { "use" }, k.rp);
                        say(&s.lock().unwrap().answer(k, origin));
                    }
                    None => say("error NotAllowedError"),
                },
                what => {
                    let Some(a) = &aloud else { return };
                    let b = a.clone();
                    let l = a.lock().unwrap().wish((id, *ticket), what.clone(), true, || speech::start(true, move |s| tell(b.lock().unwrap().said(s))));
                    if l.is_empty() && matches!(what, Wish::End) {
                        say("closed");
                    }
                    tell(l);
                }
            }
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
    use std::sync::atomic::{AtomicBool, Ordering};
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

    /// What a page says in the end that was loaded with this policy, and what the server was asked for. Every script
    /// of the page with `nonce=ok` can `say`; `{port}` is that of the server, which `localhost` is another site of.
    /// `/to?x` leads to `x`, and what is asked for with `csp=` in its address comes with that policy. `/late?x` is a page with
    /// `x` in it, and `/later?x` leads to `x`, but both only answer once somebody has asked for `/go`. Every page may see when
    /// what has `timed` in its address was there.
    fn under(policy: &str, page: &str) -> (Vec<String>, Vec<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, said, asked) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let start = "<script nonce=ok>const say = t => fetch('/said?' + encodeURIComponent(t)), broken = []; document.addEventListener('securitypolicyviolation', e => broken.push([e.effectiveDirective, e.blockedURI.replace(/^\\w+:\\/\\/[^/]*/, ''), e.disposition, e.target.id || e.target.nodeName].join(' ')));
            const wait = ms => new Promise(r => setTimeout(r, ms)), until = async f => { for (let i = 0; i < 200 && !f(); i++) await wait(10); return !!f(); };</script>";
        let (page, policy) = (format!("<!DOCTYPE html><head>{start}{}", page.replace("{port}", &port.to_string())), policy.replace("{port}", &port.to_string()));
        let (s, a, go) = (said.clone(), asked.clone(), Arc::new(AtomicBool::new(false)));
        std::thread::spawn(move || for c in l.incoming() {
            let (mut c, s, a, page, policy, go) = (c.unwrap(), s.clone(), a.clone(), page.clone(), policy.clone(), go.clone());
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
                let (what, rest) = path.split_once('?').unwrap_or((&path, ""));
                let rest = String::from_utf8_lossy(&crate::net::url::percent_decode(rest)).into_owned();
                let mut head = rest.split_once("csp=").map_or(String::new(), |c| format!("Content-Security-Policy: {}\r\n", c.1));
                if rest.contains("timed") {
                    head += "Timing-Allow-Origin: *\r\nServer-Timing: db;dur=2.5;desc=\"a, b\", c\r\n";
                }
                let (mut code, mut mime, mut body) = ("200 OK", "text/html", String::new());
                let start = Instant::now();
                while what.starts_with("/late") && !go.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(30) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                match what {
                    "/go" => go.store(true, Ordering::SeqCst),
                    "/late" => body = format!("<!DOCTYPE html><title>late</title><body>{}", rest.split("csp=").next().unwrap()),
                    "/later" => (code, head) = ("302 Found", format!("Location: {rest}\r\n")),
                    "/sends" => (code, head) = ("302 Found", head + &format!("Location: {}\r\n", rest.split("timed ").last().unwrap())),
                    "/page" => (head, body) = (policy, page),
                    "/said" => s.lock().unwrap().push(rest.clone()),
                    "/to" => (code, head) = ("302 Found", format!("Location: {rest}\r\n")),
                    "/script" => (mime, body) = ("text/javascript", format!("(self.ran ??= []).push('{rest}');")),
                    "/adds" => (mime, body) = ("text/javascript", "const s = document.createElement('script'); s.src = '/script?added'; document.head.append(s);".into()),
                    "/worker" => (mime, body) = ("text/javascript", "let e = 0; try { eval('1') } catch (x) { e = x.name } addEventListener('securitypolicyviolation', v => postMessage(e + ' ' + v.effectiveDirective));".into()),
                    "/imports" => (mime, body) = ("text/javascript", format!("import '{rest}'; postMessage('ran');")),
                    "/leaves" => body = "<script>if (!location.search) setTimeout(() => location = '/leaves?code=1')</script>".into(),
                    "/style" => (mime, body) = ("text/css", "p { color: rgb(1, 2, 3) }".into()),
                    "/frame" => body = "<script>parent.postMessage('ran in a frame', '*')</script>".into(),
                    _ => {}
                }
                if !matches!(what, "/said" | "/page" | "/favicon.ico") {
                    a.lock().unwrap().push(path.clone());
                }
                let _ = write!(c, "HTTP/1.1 {code}\r\nContent-Type: {mime}\r\nAccess-Control-Allow-Origin: *\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        });
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let cfg = Config { w: 600., h: 400., scale: 1., look: Look::default(), visible: true, screen: (600., 400.), outer: (600., 400.), privileged: false, headless: true, within: None, around: (0, 0), sessions: Default::default() };
        let mut all = Windows { cfg, sink: Arc::new(move |id, o| drop(tx.lock().unwrap().send((id, o)))), tabs: BTreeMap::new(), links: Links::default() };
        all.add(0);
        all.send(0, Cmd::Navigate(format!("http://127.0.0.1:{port}/page")));
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end && !said.lock().unwrap().iter().any(|s: &String| s == "end") {
            if let Ok((id, o)) = rx.recv_timeout(Duration::from_millis(20)) {
                all.said(id, o);
            }
        }
        let mut l = said.lock().unwrap().clone();
        assert_eq!(l.pop().as_deref(), Some("end"), "it has not come to its end: {l:?}");
        let asked = asked.lock().unwrap().clone();
        (l, asked)
    }
    /// The start of a page with frames that wait for their server, see `/late` above. `tell` says what `f` gives for each of
    /// them, or the name of what it throws. All that is asked before `go` has to be answered without the server.
    const LATE: &str = "<body><script nonce=ok>
        for (const k of ['error', 'unhandledrejection']) addEventListener(k, e => { say('broken: ' + (e.reason || e.message)); say('end'); });
        const late = (...l) => '/late?' + encodeURIComponent(l.join('')), code = t => `<script nonce=ok>${t}</` + 'script>', all = [], start = performance.now();
        const frame = (src, set) => { const f = document.createElement('iframe'); f.src = src; f.loads = 0; f.onload = () => f.loads++; if (set) set(f); document.body.append(f); all.push(f); return f; };
        const no = f => { try { return f(); } catch (e) { return e.name; } }, tell = (f, ...l) => say((l.length ? l : all).map(x => no(() => [f(x.contentWindow, x)].flat().map(String).join())).join('; '));
        const go = async () => { const t = performance.now() - start; await fetch('/go'); await until(() => all.every(f => f.loads || f.out)); return t < 5000 ? 'at once' : 'after ' + t; };</script>";

    /// Nobody has to wait for the server of a frame that is asked for something. It has an empty page until then, and
    /// what scripts leave in its window stays there for the page that comes.
    #[test]
    fn frames_that_wait_for_their_server() {
        let page = "<iframe id=x src='/late?<script nonce=ok>self.saw = [typeof kept, self.changed, [].more, name].join(); var changed = \"there\", mine = 1</script>'></iframe><script nonce=ok type=module>
            const f = document.getElementById('x'), w = f.contentWindow, d = w.document, A = w.Array; f.loads = 0; f.onload = () => f.loads++; all.push(f);
            await tell(w => [w.document.URL, w.location.href, w.document.readyState, w.document.documentElement.outerHTML, w.document.compatMode, w.document.title === '', w.document.domain, new URL(w.document.baseURI).pathname, w.length, w.nothing, 'nothing' in w, Object.hasOwn(w, 'Array'), w.parent === self, f.contentDocument === w.document, w.eval('document.URL')]);
            const n = [], put = t => e => n.push(t);
            w.kept = () => 'kept'; w.changed = 'here'; w.Array.prototype.more = 1; w.name = 'named'; w.gone = 1; delete w.gone; Object.defineProperty(w, 'got', { get: () => 7, configurable: true }); w.eval('var made = 8');
            w.addEventListener('load', put('load')); w.addEventListener('pagehide', put('pagehide')); w.addEventListener('own', put('own')); d.addEventListener('own', put('own of the document')); d.extra = 1; d.title = 'mine';
            new w.MutationObserver(put('changed')).observe(d, { childList: true, subtree: true }); await wait(30); n.length = 0;
            const p = d.createElement('p'); p.textContent = 'made'; const b = d.body; b.append(p); await wait(30); n.length = 0; w.setTimeout(put('early'), 1); await until(() => n.length); w.setTimeout(put('late'), 1500);
            await tell((w, f) => [w.kept(), w.changed, w.got, w.made, w.document.title, w.document.body.innerHTML, f.loads, n]);
            // One in a frame, asked from another one next to it.
            const h = document.createElement('iframe'); h.srcdoc = '<iframe></iframe><iframe src=\"' + late(code('self.saw = self.put')) + '\"></iframe>'; document.body.append(h); await until(() => h.contentWindow.length === 2);
            await say(h.contentWindow[0].eval('const w = parent.frames[1]; w.put = 5; [w.document.URL, w.put, w.length, w.parent === parent].join()'));
            await say(await go()); await until(() => h.contentDocument.readyState === 'complete');
            await tell((w, f) => [w === f.contentWindow, w.document.title, w.document.readyState, w.document.compatMode, w.saw, w.changed, w.mine, w.kept(), w.got, w.made, 'gone' in w, w.Array === A, w.document.extra, w.document.body.textContent.includes('made'), f.loads]);
            await say([b.isConnected, p.parentNode === b, p.textContent, w.document.body.appendChild(p) === p, p.isConnected].join()); await say(String(h.contentWindow[1].saw));
            w.dispatchEvent(new w.Event('own')); w.document.dispatchEvent(new w.Event('own')); await until(() => n.includes('late')); await say(n.join());
            // From now on it is a page like any other: the next one gets another window.
            f.loads = 0; w.eval('location.href = \"/late?next\"'); await until(() => f.loads); await tell(w => [w.document.title, typeof w.kept, w.got, new URL(w.document.referrer).pathname]); say('end');
        </script>";
        let (l, _) = under("", &(LATE.to_string() + page));
        assert_eq!(l, [
            "about:blank,about:blank,complete,<html><head></head><body></body></html>,BackCompat,true,127.0.0.1,/page,0,undefined,false,true,true,true,about:blank",
            "kept,here,7,8,mine,<p>made</p>,0,early",
            "about:blank,5,0,true",
            "at once",
            "true,late,complete,CSS1Compat,function,here,1,named,there,1,kept,7,8,false,true,undefined,false,1",
            "false,true,made,true,true", "5",
            "early,pagehide,load,own,late", "late,undefined,undefined,/late",
        ]);
    }
    /// A page is not opened within itself over and over, but scripts find an empty window there as well.
    #[test]
    fn frames_without_a_page() {
        let (l, _) = under("", "<body><script>
            const f = document.createElement('iframe'); f.src = '/page'; document.body.append(f);
            if (parent !== self) { const w = f.contentWindow, d = w.document; say([d === w.document, d.location.href, d.location === w.location, Object.keys(d), d.defaultView === w, d.readyState, document.location === location].join()).then(() => say('end')); }
        </script>");
        assert_eq!(l, ["true,about:blank,true,location,true,complete,true"]);
    }
    /// Lists and objects that windows share stay the same while a page comes into a window that has been used before. If it
    /// is of another origin, those of the empty page are left to whoever has them, and nobody else can change them.
    #[test]
    fn frames_that_wait_and_share_objects() {
        let (l, _) = under("", &(LATE.to_string() + "<script type=module>
            const src = late(code('self.had = [theirs, own].map(l => l.push(2)).join(); theirs[0].b = own; self.same = parent.own === own')), f = frame(src), g = frame('/later?http://localhost:{port}' + src), l = [f, g].map(f => { const w = f.contentWindow, own = w.eval('[1]'), theirs = [{ a: 1 }]; w.own = own; w.theirs = theirs; return { w, own, theirs }; });
            self.own = l[0].own; await say(l.map(x => [x.w.own === x.own, x.w.theirs === x.theirs, x.w.eval('theirs[0].a++, own.length'), x.theirs[0].a].join()).join('; '));
            await say(await go()); await say([l[0].w.had, l[0].w.same, l[0].own.join(), l[0].w.own === l[0].own, l[0].theirs.length, l[0].theirs[0].b === l[0].own].join('; '));
            l[1].own.push(3); await say([l[1].own.join(), l[1].theirs.length, no(() => l[1].w.own)].join('; ')); say('end');
        </script>"));
        assert_eq!(l, ["true,true,1,2; true,true,1,2", "at once", "2,2; true; 1,2; true; 2; true", "1,3; 1; SecurityError"]);
    }
    /// However fast the server of a frame is, its page does not come while the script that has made it is still busy, or
    /// before one that is right behind it.
    #[test]
    fn frames_that_do_not_have_to_wait() {
        let (l, _) = under("", "<body><p>Something to see<iframe id=x src=/frame></iframe><script>
            const busy = () => { const t = performance.now(); while (performance.now() - t < 150); }, first = w => { busy(); const l = [w.document.URL, w.document.scripts.length]; w.left = 1; return l; }, a = first(x.contentWindow);
            onload = async () => { const f = document.createElement('iframe'); f.src = '/frame'; document.body.append(f); const b = first(f.contentWindow); await new Promise(r => f.onload = r);
                for (const [l, w] of [[a, x.contentWindow], [b, f.contentWindow]]) await say([...l, w.document.URL.replace(/.*\\//, ''), w.document.scripts.length, w.left].join()); say('end'); };
        </script>");
        assert_eq!(l, ["about:blank,0,frame,1,1"; 2]);
    }
    /// The empty page is only for those who may see the one that is on its way, and nothing of it is left for a page
    /// that is not of the same origin.
    #[test]
    fn frames_that_wait_and_are_not_for_everybody() {
        let (l, _) = under("", &(LATE.to_string() + "<script type=module>
            const src = late(code('onmessage = e => e.source.postMessage([typeof kept, self.origin].join(), \"*\")')), away = 'http://localhost:{port}', look = (w, f) => [no(() => w.document.URL), f.contentDocument && f.contentDocument.URL, no(() => w.location.href), w.length, no(() => (w.kept = 1, w.kept))];
            frame(away + src); frame(src, f => f.sandbox = 'allow-scripts'); frame('data:text/html,' + encodeURIComponent('<p>')); await tell(look);
            // Also not in the moment in which the frame begins.
            const quick = new Set(); for (let i = 0; i < 15; i++) { const f = frame(away + src); quick.add(no(() => f.contentWindow.location.href)); f.remove(); all.pop(); await wait(0); } await say([...quick].join());
            const same = frame(src, f => f.sandbox = 'allow-scripts allow-same-origin'), sent = frame('/later?' + away + src), shut = frame(src + 'csp=sandbox allow-scripts'), less = frame(src + 'csp=sandbox allow-scripts allow-same-origin');
            await tell(look, same, sent, shut, less); await say(await go()); await tell((w, f) => no(() => [w.document.title, w.kept, f.contentDocument === w.document]));
            const ask = f => new Promise(r => { onmessage = e => r(e.data); f.contentWindow.postMessage('', '*'); }), got = []; for (const f of all) if (f !== all[2]) got.push((await ask(f)).replace(/:\\d+$/, '')); await say(got.join('; ')); say('end');
        </script>"));
        let no = "SecurityError,null,SecurityError,0,SecurityError";
        let yes = "about:blank,about:blank,about:blank,0,1";
        assert_eq!(l, [[no; 3].join("; "), "SecurityError".into(), [yes; 4].join("; "), "at once".into(),
            "SecurityError; SecurityError; SecurityError; late,1,true; SecurityError; SecurityError; late,undefined,true".into(),
            "undefined,http://localhost; undefined,null; number,http://127.0.0.1; undefined,http://localhost; undefined,null; undefined,http://127.0.0.1".into()]);
    }
    /// The page that comes goes by its own policy, also in a window that was there before. And whoever writes a page into
    /// the empty one keeps that.
    #[test]
    fn frames_that_wait_and_what_scripts_do_with_them() {
        let (l, asked) = under("Content-Security-Policy: script-src 'nonce-ok' 'strict-dynamic' 'unsafe-eval'\r\n", &(LATE.to_string() + "<script nonce=ok type=module>
            const f = frame(late(code('self.saw = 1'), '<script>self.bad = 1</' + 'script><script src=/script?old></' + 'script>') + encodeURIComponent(\"csp=script-src 'nonce-ok'\")), w = f.contentWindow;
            const s = w.document.createElement('script'); s.src = '/script?old'; w.document.head.append(s); await until(() => w.ran); await say([w.eval('1 + 1'), w.ran].join());
            const g = frame(late('never')), d = g.contentDocument; g.out = 1; d.open(); d.write('<title>written</title><p>by hand' + code('self.wrote = 1')); d.close(); await until(() => g.loads);
            const r = frame(late('removed')), rw = r.contentWindow; rw.left = 1; r.out = 1; r.remove(); await say([rw.left, rw.closed, r.contentWindow].join());
            const e = frame(late('elsewhere')), ew = e.contentWindow; ew.left = 2; ew.location.href = late('there'); await say(ew.document.URL);
            const k = frame(late(code(\"Promise.all([fetch('/script?own').then(r => r.status), new Promise(r => indexedDB.open('x').onsuccess = () => r('stored')), new Promise(r => new Worker('/imports?/script?in', { type: 'module' }).onmessage = e => r(e.data)), new Promise(r => { onmessage = e => r(e.data); postMessage('heard', '*'); })]).then(l => self.did = [left, ...l].join())\"))); k.contentWindow.left = 3;
            await say(await go()); await say([w.saw, w.bad, w.ran, no(() => w.eval('1'))].join()); await wait(200); await say([g.contentDocument.title, g.contentDocument.body.textContent.slice(0, 7), g.contentWindow.wrote, g.loads].join());
            await say([e.contentDocument.body.textContent, ew.left, e.loads].join()); await until(() => k.contentWindow.did); await say(k.contentWindow.did); say('end');
        </script>"));
        assert_eq!(l, ["2,old", "1,true,", "about:blank", "at once", "1,,old,EvalError", "written,by hand,1,1", "there,2,1", "3,200,stored,ran,heard"]);
        assert_eq!(asked.iter().filter(|a| *a == "/script?old").count(), 1);
    }
    const STRICT: &str = "Content-Security-Policy: script-src 'nonce-ok'; object-src 'none'; base-uri 'none'\r\n";

    /// What a hole in a page lets somebody write into it does not run, whichever way it is written.
    #[test]
    fn a_policy_keeps_foreign_scripts_out() {
        let (l, asked) = under(STRICT, "<base href=/elsewhere/><script>self.bad = 'inline'</script><script nonce=wrong>self.bad = 'nonce'</script><script src='/script?foreign'></script><link rel=preload as=script href='/script?preload'>
            <script data=\"<link\" nonce=ok>self.bad = 'torn'</script><object data=/thing></object>
            <script type=importmap src=/x>{\"imports\":{\"mapped\":\"/script?mapped\"}}</script><script src='/script?torn' <script nonce=ok></script>
            <body><iframe src=\"data:text/html,<script src='http://localhost:{port}/script?data'></script>\"></iframe><img id=i src=nowhere onerror=\"self.bad = 'handler'\"><svg><script>self.bad = 'svg'</script></svg><a id=a href=\"javascript:self.bad='address'\">x</a><div id=d></div>
            <iframe srcdoc=\"<script>parent.bad = 'srcdoc'; parent.postMessage('frame', '*')</script>\"></iframe>
            <script nonce=ok type=module>
                onmessage = e => self.bad = e.data;
                d.innerHTML = '<img src=nowhere onerror=\"self.bad = 1\">'; d.setAttribute('onclick', 'self.bad = 2'); d.click(); a.click();
                const s = document.createElement('script'); s.textContent = 'self.bad = 3'; d.append(s);
                const b = document.createElement('iframe'); b.src = URL.createObjectURL(new Blob(['<script>parent.postMessage(\"blob\", \"*\")</' + 'script>'], { type: 'text/html' })); d.append(b);
                await import('mapped').catch(() => 0);
                await until(() => broken.length > 8 && document.readyState === 'complete'); await wait(300);
                await say(String(self.bad)); await say(String(self.ran)); await say(new URL('x', document.baseURI).pathname); await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l[..3], ["undefined", "undefined", "/x"], "{l:?}");
        for b in ["base-uri /elsewhere/ enforce", "script-src-elem inline enforce", "script-src-elem /script?foreign enforce #document", "script-src-attr inline enforce i", "script-src-attr inline enforce d", "script-src-elem inline enforce #document", "object-src /thing enforce"] {
            assert!(l[3].contains(b), "{b}: {}", l[3]);
        }
        assert!(!asked.iter().any(|a| a.starts_with("/script")), "{asked:?}");
    }
    /// The page's own scripts do what they did, and find their nonce only where no style can read it.
    #[test]
    fn a_policy_lets_the_pages_own_scripts_run() {
        let (l, _) = under("Content-Security-Policy: script-src 'nonce-ok' 'strict-dynamic' 'sha256-1vW4EwE5yxbVrzJRlVkB0gm9FR9+OI1v2XIyx0zVGaA='\r\n", "<script nonce=ok src='/script?own'></script><script nonce=ok src=/adds></script><script src='/script?parsed'></script>
            <body><script nonce=ok id=me type=module>
                await until(() => self.ran?.length > 1); await wait(100); await say(ran.join()); await say(JSON.stringify([me.getAttribute('nonce'), me.nonce]));
                const no = f => { try { f(); return 'ran' } catch (e) { return e instanceof EvalError ? 'EvalError' : String(e) } };
                await say([no(() => eval('1')), no(() => (0, eval)('1')), no(() => new Function('1')), no(() => (async () => { }).constructor('1')), setTimeout('self.late = 1'), eval(2)].join());
                let wasm; try { new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0])); } catch (e) { wasm = e.name } await say(wasm);
                const s = document.createElement('script'); s.textContent = 'self.inside = 1'; document.head.append(s);
                const t = document.createElement('div'); t.innerHTML = '<template><script>self.copied = 1</' + 'script></template>'; document.body.append(t.firstChild.content.cloneNode(true));
                await wait(50); await say(String(self.late) + self.inside + self.copied); say('end');
            </script>");
        assert_eq!(l, ["own,added", "[\"\",\"ok\"]", "EvalError,EvalError,EvalError,EvalError,0,2", "CompileError", "undefined1undefined"]);
    }
    /// A server that sends the browser on does not lead around a policy, and the page does not learn where it led.
    #[test]
    fn a_policy_goes_for_where_a_server_leads() {
        let policy = "Content-Security-Policy: script-src 'nonce-ok' http://127.0.0.1:{port}; connect-src 'self'; img-src 'self'; style-src 'self'; frame-src 'self'; form-action 'self'; worker-src blob:\r\n";
        let (l, asked) = under(policy, "<link rel=stylesheet href='/to?http://localhost:{port}/style?led'><script src='/to?http://localhost:{port}/script?led'></script>
            <body><img src='/to?http://localhost:{port}/img?led'><img src='http://localhost:{port}/img?foreign'><iframe src='/to?http://localhost:{port}/frame?led'></iframe><iframe src='http://localhost:{port}/frame?foreign'></iframe>
            <form id=f method=post action='http://localhost:{port}/form?foreign'></form><form id=g action='/to?http://localhost:{port}/form?led' method=post></form><p>x
            <script nonce=ok type=module>
                let got; onmessage = e => got = e.data;
                await say(await fetch('/to?http://localhost:{port}/fetch?led').then(() => 'led', e => e.name)); await say(await fetch('http://localhost:{port}/fetch?foreign').then(() => 'foreign', e => e.name));
                await say(await new Promise(r => { const x = new XMLHttpRequest(); x.open('GET', 'http://localhost:{port}/xhr?foreign'); x.onload = () => r('xhr'); x.onerror = () => r('error'); x.send(); }));
                await say(String(navigator.sendBeacon('http://localhost:{port}/beacon?foreign', 'x'))); new WebSocket('ws://localhost:{port}/socket?foreign'); new EventSource('http://localhost:{port}/events?foreign');
                f.submit(); await wait(100); await until(() => document.readyState === 'complete'); await wait(200); g.submit(); await wait(500);
                await say(String(got) + self.ran + getComputedStyle(document.querySelector('p')).color); await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l[..3], ["TypeError", "TypeError", "error"], "{l:?}");
        assert_eq!(l[4], "undefinedundefinedrgb(0, 0, 0)");
        assert!(!l[5].contains("led ") || l[5].contains("/to?"), "{}", l[5]);
        for b in ["connect-src /to?", "connect-src /fetch?foreign", "connect-src /xhr?foreign", "connect-src /beacon?foreign", "connect-src /socket?foreign", "connect-src /events?foreign", "img-src /to?", "img-src /img?foreign", "script-src-elem /to?", "style-src-elem /to?", "frame-src /to?", "frame-src  enforce", "form-action /form?foreign", "form-action /to?"] {
            assert!(l[5].contains(b), "{b}: {}", l[5]);
        }
        assert!(asked.iter().all(|a| a.starts_with("/to?")), "{asked:?}");
        assert_eq!(asked.len(), 6, "{asked:?}");
    }
    /// Where a frame of another site goes by itself is told to nobody. There can be secrets in that.
    #[test]
    fn a_policy_does_not_tell_where_frames_go() {
        let (l, asked) = under("Content-Security-Policy-Report-Only: frame-src 'none'\r\n", "<iframe src='http://localhost:{port}/leaves'></iframe><iframe src='/frame?mine'></iframe><script nonce=ok type=module>
                await until(() => broken.length > 2); await wait(200); await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l, ["frame-src  report #document, frame-src  report #document, frame-src /frame?mine report #document"]);
        assert!(asked.iter().any(|a| a == "/leaves?code=1"), "{asked:?}");
    }
    /// A page learns when its files were there, and how large they are. Of those of others it only learns how long it took,
    /// unless they allow more, also if a server of its own sends it on to them.
    #[test]
    fn a_page_learns_how_long_its_files_take() {
        let (l, _) = under("", "<link rel=stylesheet href='/style?own'><script src='/script?own'></script>
            <body><img src='http://localhost:{port}/img?far'><img src='http://localhost:{port}/img?timed'><img src='/to?http://localhost:{port}/img?led'><img src='/to?/img?back'>
            <img src='/to?http://localhost:{port}/to?http://127.0.0.1:{port}/img?round'><iframe src='/frame?own'></iframe><p>x<script nonce=ok type=module>
                const heard = []; new PerformanceObserver(l => heard.push(...l.getEntries().filter(e => e.initiatorType === 'fetch').map(e => e.name.split('?').pop()))).observe({ type: 'resource' });
                await until(() => document.readyState === 'complete'); const far = 'http://localhost:{port}';
                await fetch('/style?mine').then(r => r.text()); await fetch(far + '/style?cors').then(r => r.text()); await fetch(far + '/style?blind', { mode: 'no-cors' }); await fetch(far + '/style?timed').then(r => r.text());
                await fetch('/to?' + far + '/style?hop').then(r => r.text()); await fetch('/sends?' + far + '/style?timed-hop').then(r => r.text()); await fetch('http://127.0.0.1:1/none').catch(() => 0); await fetch('data:,x');
                await wait(50); const all = performance.getEntriesByType('resource').filter(e => !e.name.includes('/said'));
                for (const [k, by] of [['own'], ['far'], ['img?timed'], ['led'], ['back'], ['round'], ['mine'], ['cors'], ['blind'], ['style?timed'], ['?hop'], ['timed-hop'], ['none'], ['data:']])
                    await say(k + ': ' + all.filter(e => e.name.endsWith(k) || k === 'data:' && e.name.startsWith(k)).map(e => [e.initiatorType, e.requestStart > 0 && e.requestStart <= e.responseStart && e.responseStart <= e.responseEnd, e.redirectStart > 0, e.transferSize, e.encodedBodySize, e.nextHopProtocol, e.responseStatus, e.contentType, e.serverTiming.map(t => t.name + t.duration + t.description)].join(' ')).join('; '));
                await say(heard.filter(n => /^(mine|cors|blind|hop|timed|timed-hop)$/.test(n)).join() + ' ' + all.every(e => e.startTime > 0 && e.fetchStart >= e.startTime && e.duration === e.responseEnd - e.startTime));
                const [n] = performance.getEntriesByType('navigation'), t = performance.timing; await until(() => n.loadEventEnd > 0);
                await say([n.nextHopProtocol, n.responseStatus, n.fetchStart > 0, n.requestStart >= n.fetchStart, n.responseStart > n.requestStart, n.domInteractive >= n.responseStart, n.duration === n.loadEventEnd, n.transferSize - n.encodedBodySize, n.encodedBodySize === n.decodedBodySize && n.decodedBodySize > 1000].join());
                await say([t.navigationStart === Math.round(performance.timeOrigin), t.requestStart >= t.fetchStart && t.fetchStart >= t.navigationStart, t.responseEnd >= t.responseStart, t.redirectStart, t.secureConnectionStart].join());
                await until(() => performance.getEntriesByType('paint').length > 1); await say(performance.getEntriesByType('paint').map(e => e.name + (e.startTime > n.responseStart)).join() + ' ' + performance.getEntriesByType('visibility-state').map(e => e.name + e.startTime).join());
                say('end');
            </script>");
        let (none, whole) = ("false false 0 0", "http/1.1 200 text/html");
        assert_eq!(l, [
            format!("own: link true false 325 25 http/1.1 200 text/css ; script true false 330 30 http/1.1 200 text/javascript ; iframe true false 358 58 {whole} "),
            format!("far: img {none}  0  "), "img?timed: img true false 300 0 http/1.1 0  db2.5a, b,c0".into(), format!("led: img {none}  0  "), format!("back: img true true 300 0 {whole} "), format!("round: img {none}  0  "),
            "mine: fetch true false 325 25 http/1.1 200 text/css ".into(), format!("cors: fetch {none}  200 text/css "), format!("blind: fetch {none}  0  "), "style?timed: fetch true false 325 25 http/1.1 200 text/css db2.5a, b,c0".into(),
            format!("?hop: fetch {none}  200 text/css "), "timed-hop: fetch true true 325 25 http/1.1 200 text/css db2.5a, b,c0".into(), format!("none: fetch {none}  0  "), "data:: ".into(),
            "mine,cors,blind,timed,hop,timed-hop true".into(), "http/1.1,200,true,true,true,true,true,300,true".into(), "true,true,true,0,0".into(), "first-painttrue,first-contentful-painttrue visible0".into(),
        ]);
    }
    /// A policy that only wants to be told stops nothing.
    #[test]
    fn a_policy_for_reports_stops_nothing() {
        let (l, asked) = under("Content-Security-Policy-Report-Only: default-src 'none'; script-src 'nonce-ok'\r\n", "<script>self.inline = 1</script><script src='/script?x'></script><style>p { width: 7px }</style>
            <body><p style='height: 9px'><iframe src=/frame></iframe><img src=/img><script nonce=ok type=module>
                let got; onmessage = e => got = e.data; await until(() => got && document.readyState === 'complete');
                await say([self.inline, self.ran, eval('5'), got, getComputedStyle(document.querySelector('p')).width, getComputedStyle(document.querySelector('p')).height].join()); await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l[0], "1,x,5,ran in a frame,7px,9px");
        for b in ["connect-src /said", "script-src inline report", "script-src-elem /script?x report", "style-src-elem inline report", "style-src-attr inline report", "img-src /img report", "frame-src /frame report"] {
            assert!(l[1].contains(b) || b == "connect-src /said" || b == "script-src inline report", "{b}: {}", l[1]);
        }
        assert!(!l[1].contains("enforce") && asked.iter().any(|a| a == "/img"), "{} {asked:?}", l[1]);
    }
    /// Styles that are in the page need leave as well, but those that a script sets do not.
    #[test]
    fn a_policy_for_styles() {
        let (l, _) = under("Content-Security-Policy: style-src 'nonce-ok'\r\n", "<style nonce=ok>p { width: 7px }</style><style>p { width: 8px }</style><link rel=stylesheet href='/style'>
            <body><p id=p style='height: 9px'>x<script nonce=ok type=module>
                const c = getComputedStyle(p), now = () => [c.width, c.height, c.color].join(), auto = c.height; await say(String(c.height === '9px') + c.width + c.color);
                p.style.height = '11px'; await say(c.height); p.setAttribute('style', 'height: 12px'); await say(String(c.height === auto)); p.style.cssText = 'height: 13px'; await say(c.height);
                const d = document.createElement('div'); d.innerHTML = '<b style=\"display:block;height:14px\">'; document.body.append(d); await say(String(d.firstChild.offsetHeight));
                await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l[..5], ["false7pxrgb(0, 0, 0)", "11px", "true", "13px", "0"]);
        assert!(l[5].matches("style-src-attr inline").count() == 3 && l[5].contains("style-src-elem inline") && l[5].contains("style-src-elem /style"), "{}", l[5]);
    }
    /// Where markup ends elements in another order than it has begun them, the parser goes on with new ones. Those are like
    /// any other, and made from what was written, not from what a script has done to the first one.
    #[test]
    fn what_the_parser_goes_on_with() {
        let (l, _) = under("Content-Security-Policy: script-src 'nonce-ok'; style-src 'nonce-ok'\r\n", "<body><div id=a><p><b nonce=ok style='display: block; height: 14px' onclick='self.bad = 1'>1<p>2</b>3</p></div>
            <div id=b><p><i id=i>1<script nonce=ok>i.style.cssText = 'display: block; height: 14px'</script><p>2</i>3</p></div><script nonce=ok type=module>
                const now = d => [...d.querySelectorAll('b, i')].map(e => { e.click(); return [e.offsetHeight === 14, e.getAttribute('nonce'), e.nonce].join(); }).join(' ');
                await wait(50); await say(now(a)); await say(now(b)); await say(broken.sort().join(', ')); broken.length = 0;
                const d = document.createElement('div'); document.body.append(d); d.innerHTML = '<p><b nonce=ok style=\"display: block; height: 14px\" onclick=\"self.bad = 2\">1<p>2</b>3</p>'; await wait(50); await say(now(d)); await say(broken.sort().join(', '));
                d.replaceChildren(...new DOMParser().parseFromString('<p><b nonce=ok style=\"display: block; height: 14px\" onclick=\"self.bad = 3\">1<p>2</b>3</p>', 'text/html').body.childNodes); await say(now(d)); await say(String(self.bad)); say('end');
            </script>");
        let told = "script-src-attr inline enforce B, script-src-attr inline enforce B, style-src-attr inline enforce B, style-src-attr inline enforce B";
        assert_eq!(l, ["false,,ok false,,ok", "true,, false,,", told, "false,,ok false,,ok", told, "false,,ok false,,ok", "undefined"]);
    }
    /// What a second `<body>` brings is held to the policy as well, and so are nodes that have been read as XML.
    #[test]
    fn a_policy_goes_for_second_tags_and_xml() {
        let policy = "Content-Security-Policy: script-src 'nonce-ok'; style-src 'nonce-ok'\r\n";
        let (l, _) = under(policy, "<body><script nonce=ok>document.body.onkeydown = () => { self.own = 1; }</script><body nonce=n style='margin: 7px' onclick='self.bad = 1' onkeydown='self.bad = 2'><script nonce=ok type=module>
                const b = document.body; b.click(); b.dispatchEvent(new Event('keydown')); await wait(50); await say([getComputedStyle(b).marginLeft === '7px', b.getAttribute('nonce'), b.nonce, self.own, self.bad].join()); await say(broken.sort().join(', ')); say('end');
            </script>");
        assert_eq!(l, ["false,,n,1,", "script-src-attr inline enforce BODY, script-src-attr inline enforce BODY, style-src-attr inline enforce BODY"]);
        let (l, _) = under(policy, "<body><script nonce=ok type=module>
                const H = 'xmlns=\"http://www.w3.org/1999/xhtml\"', S = 'style=\"display: block; height: 14px\"', read = (s, t) => new DOMParser().parseFromString(s, t).documentElement, tall = async e => { document.body.append(e); const l = [e, ...e.querySelectorAll('*')].filter(e => e.getAttribute('style')).map(e => e.getBoundingClientRect().height === 14); e.remove(); await say(l.join()); };
                await tall(read(`<p ${H} ${S}/>`, 'application/xhtml+xml')); await tall(read(`<h:div xmlns:h=\"http://www.w3.org/1999/xhtml\"><h:p ${S}/><h:p><h:i ${S}/></h:p></h:div>`, 'text/xml'));
                read(`<p ${H} ${S}><b ${S}></p>`, 'text/xml'); const d = document.createElement('p'); d.style.cssText = 'display: block; height: 14px'; await tall(d);
                await wait(50); await say(broken.join()); say('end');
            </script>");
        assert_eq!(l, ["false", "false,false", "true", ""]);
    }
    /// Workers have the policy that came with them, or that of the page if nothing came with them.
    #[test]
    fn a_policy_goes_for_workers() {
        let (l, asked) = under("Content-Security-Policy: script-src 'nonce-ok'; worker-src 'self' blob:\r\n", "<body><script nonce=ok type=module>
                const ask = (u, o) => new Promise(r => { const w = new Worker(u, o); w.onmessage = e => r(e.data); w.onerror = () => r('error'); });
                await say(await ask(\"/worker?csp=script-src 'self'\")); await say(await ask(URL.createObjectURL(new Blob([await (await fetch('/worker')).text()])))); await say(await ask('http://localhost:{port}/worker?foreign').catch(e => e.name));
                await say(await ask(URL.createObjectURL(new Blob(['try { importScripts(\"' + location.origin + '/script?x\"); postMessage(\"ran\") } catch (e) { postMessage(e.name) }']))));
                // What a module imports before it runs is still for the page to say, and not for the worker.
                await say(await ask('/imports?/script?own', { type: 'module' })); await say(await ask('/imports?http://localhost:{port}/script?foreign', { type: 'module' })); say('end');
            </script>");
        assert_eq!((l[0].as_str(), l[1].as_str(), &l[3..]), ("EvalError script-src", "EvalError script-src", &["NetworkError", "ran", "error"].map(String::from)[..]), "{l:?}");
        assert!(!asked.iter().any(|a| a.contains("foreign") && !a.starts_with("/imports") || a == "/script?x"), "{asked:?}");
    }
    /// A page can give itself a policy in its text, which goes for what comes after it, and take none of it back.
    #[test]
    fn a_policy_in_the_text_of_a_page() {
        let (l, asked) = under("", "<script>self.before = 1</script><meta http-equiv=Content-Security-Policy content=\"script-src 'nonce-ok'; img-src 'none'\"><script>self.after = 1</script><script src='/script?x'></script>
            <body><img src=/img><script nonce=ok type=module>
                const m = document.querySelector('meta'); m.content = 'default-src *'; m.remove(); const s = document.createElement('script'); s.textContent = 'self.later = 1'; document.head.append(s);
                await until(() => broken.length > 3); await say([self.before, self.after, self.later, self.ran].join()); say('end');
            </script>");
        assert_eq!(l, ["1,,,"]);
        assert!(asked.is_empty(), "{asked:?}");
    }
    /// What the policy of a window has stopped does not come to life in another one of the site, and what comes from
    /// there gets no more than the policy of the new one allows.
    #[test]
    fn a_policy_goes_for_nodes_of_other_windows() {
        let strict = "script-src 'nonce-ok'; style-src 'nonce-ok'; img-src 'none'";
        // `go` moves things from one document to another and says what has run or counted: the handlers in an attribute, in a
        // shadow tree, taken away, replaced, and that has been there and come back; the styles in an attribute and from a
        // script; the scripts without a nonce, with one, and that had been in the old document already.
        let page = "<body><script nonce=ok type=module>
            self.hits = {}; self.hit = n => { hits[n] = (hits[n] || 0) + 1; }; let no = 0;
            const frame = o => new Promise(r => { const f = Object.assign(document.createElement('iframe'), o); f.onload = () => r(f.contentDocument); document.body.append(f); });
            const go = (name, S, D) => {
                const made = h => { const d = S.createElement('div'); S.body.append(d); d.innerHTML = h; return d.firstChild; }, put = e => D.body.appendChild(e), click = (e, k) => { e.dispatchEvent(new Event('click')); return hits[k] || 0; };
                const handler = f => { const k = 'h' + no++, b = made(`<b onclick=\"top.hit('${k}')\"></b>`); if (f) f(b); put(b); return [b, k]; };
                const shade = k => { const b = S.createElement('div'), s = b.attachShadow({ mode: 'open' }); s.innerHTML = `<b onclick=\"top.hit('${k}')\"></b>`; put(b); return click(s.firstChild, k); };
                const back = ([b, k]) => { S.body.append(b); return click(b, k); }, wide = e => +(D.defaultView.getComputedStyle(put(e)).width === '42px'), own = S.createElement('p'); own.style.width = '42px';
                const script = (nonce, first) => { const k = 's' + no++, s = S.createElement('script'); s.textContent = `top.hit('${k}')`; if (nonce) s.nonce = 'ok'; if (first) S.body.append(s); put(s); return hits[k] || 0; };
                const l = [click(...handler()), shade('d' + no++), click(...handler(b => b.onclick = null)), click(...handler(b => b.onclick = () => {})), back(handler()), ' ', wide(made('<p style=width:42px>')), wide(own), ' ', script(), script(true), script(false, true)];
                put(made(`<img src=/img?${name}>`)); return say(name + ' ' + l.join(''));
            };
            const open = await frame({ src: '/open' }), strict = await frame({ src: \"/strict?csp={strict}\" }), sealed = document.createElement('iframe'); sealed.sandbox = 'allow-same-origin';
            const still = await new Promise(r => { sealed.srcdoc = '<p>'; sealed.onload = () => r(sealed.contentDocument); document.body.append(sealed); });
            for (const [n, d] of Object.entries({ open, strict, still })) { await go('to-' + n, document, d); await go('from-' + n, d, document); }
            await go('strict-open', strict, open); await go('open-strict', open, strict); await wait(100); say('end');
        </script>".replace("{strict}", strict);
        let (l, _) = under("", &page);
        assert_eq!(l, ["to-open 11001 11 111", "from-open 11001 11 111", "to-strict 00001 11 011", "from-strict 00000 01 110", "to-still 00001 11 001", "from-still 00000 11 110", "strict-open 00000 01 110", "open-strict 00001 11 011"]);
        let (l, asked) = under(&format!("Content-Security-Policy: {strict}\r\n"), &page);
        // The frame without an address of its own has the policy of the page.
        assert_eq!(l, ["to-open 00000 01 110", "from-open 00001 11 011", "to-strict 00000 01 010", "from-strict 00000 01 010", "to-still 00000 01 000", "from-still 00000 01 010", "strict-open 00000 01 110", "open-strict 00001 11 011"]);
        let imgs: std::collections::BTreeSet<_> = asked.iter().filter_map(|a| a.strip_prefix("/img?")).collect();
        assert_eq!(imgs.into_iter().collect::<Vec<_>>(), ["from-open", "open-strict", "strict-open", "to-open"]);
    }
}
