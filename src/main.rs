// Windows would open a terminal next to the window.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod apart;
mod crypto;
mod css;
mod dom;
mod ext;
mod gfx;
mod given;
mod headless;
mod heap;
mod html;
mod html_entities;
mod idb;
mod json;
mod layout;
mod lock;
mod lz;
mod media;
mod net;
mod opfs;
mod page;
mod paint;
mod pool;
mod rtc;
mod serve;
mod shell;
mod svg;
mod system;
mod util;
mod wasm;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap;

const HELP: &str = "Graviton, a small web browser with its own engine.

usage: graviton [ADDRESS]...
  --profile DIR            keep settings, tabs and cookies somewhere else; without
                           this they are in the folder Graviton-Data next to the
                           program, if there is one, or else in your home folder
  --url ADDRESS            for other programs: open this address, and take nothing
                           else on the line for an option
  --allow DIR              pages from this folder may be opened; repeatable
  --extension DIR          try the extension in this folder until Graviton ends;
                           repeatable
  --unlocked               start without the lock that keeps web pages away from
                           your files, if something does not work with it
  --version
";

/// Files given on the command line are relative to the current directory.
fn address(x: String) -> String {
    let f = std::path::Path::new(&x);
    if f.is_file() { net::url::of_file(&std::path::absolute(f).unwrap_or(f.into()).to_string_lossy()) } else { x }
}

fn main() {
    page::set_up_heap();
    #[cfg(windows)]
    {
        system::careful();
        if let Some(l) = apart::cage::line() {
            apart::inside::run(l)
        }
        system::console();
    }
    #[cfg(any(target_os = "linux", windows))]
    apart::start();
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    // Links that other programs hand over are from anybody. One with a quotation mark in it could add options of its own,
    // and one with a line break would be several for a Graviton that already runs, which gets them line by line. A
    // desktop that starts Graviton from its menu has no link to put there.
    let handed = a.first().is_some_and(|x| x == "--url");
    let link = handed.then(|| std::mem::take(&mut a).split_off(1));
    if link.as_ref().is_some_and(|l| l.len() > 1 || l.iter().any(|x| x.chars().any(char::is_control))) {
        eprintln!("--url takes one address without line breaks, and nothing else");
        std::process::exit(2);
    }
    let has = |k: &str| a.iter().any(|x| x == k);
    let dir = a.iter().position(|x| x == "--profile").and_then(|i| a.get(i + 1)).map_or_else(shell::profile_dir, |d| std::path::absolute(d).unwrap_or(d.into()));
    let all = |k: &str| a.iter().enumerate().filter(|(_, x)| *x == k).filter_map(|(i, _)| a.get(i + 1).cloned()).collect::<Vec<_>>();
    let allow = all("--allow").iter().filter_map(|d| std::path::Path::new(d).canonicalize().map_err(|e| eprintln!("{d}: {e}")).ok()).collect();
    // On macOS tabs run on threads in this process, and nothing claims a sandbox.
    let mut s = shell::Start { dir, urls: vec![], allow, exts: shell::exts::folders(all("--extension")), locked: cfg!(any(target_os = "linux", windows)) && !has("--unlocked") };
    if let Some(to) = all("--fetch-pass-cli").first() {
        shell::pass::install_and_exit(to)
    } else if a.len() == 3 && a[0] == "--update" {
        shell::update::update_and_exit(&a[1], &a[2])
    } else if has("--help") || has("-h") {
        print!("{HELP}{}\n", headless::HELP);
    } else if has("--version") {
        println!("Graviton {}", env!("CARGO_PKG_VERSION"));
    } else if has("--headless") || has("--ui") {
        s.urls = all("--open");
        // On Windows, Rust's `exit` leaves out what tools/build-windows.sh needs: the counts are written when `main` ends.
        let code = if has("--ui") { shell::test::run(&a, s) } else { headless::run(&a, s) };
        if code != 0 {
            std::process::exit(code)
        }
    } else {
        system::speak_like_the_system();
        s.urls = link.unwrap_or_default().into_iter().map(address).collect();
        let mut it = a.into_iter();
        while let Some(x) = it.next() {
            if x == "--profile" || x == "--allow" || x == "--extension" {
                it.next();
            } else if x == "--unlocked" {
            } else if x.starts_with("--") {
                eprintln!("unknown option {x}\n{HELP}");
                std::process::exit(2);
            } else {
                s.urls.push(address(x));
            }
        }
        if let Err(e) = shell::run(s) {
            eprintln!("graviton: {e}");
            #[cfg(windows)]
            system::tell(&e);
            std::process::exit(1);
        }
    }
}
