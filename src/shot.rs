//! `--shot out.bmp`: renders a page off-screen, for tests and documentation.
use crate::app::App;
use crate::engine;
use crate::settings::*;
use std::time::{Duration, Instant};

pub fn run(args: &[String]) {
    let val = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let num = |k: &str, d: i32| val(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let Some(out) = val("--shot") else { return };
    let mut st = if args.iter().any(|a| a == "--mine") { Settings::load() } else { Settings::default() };
    for kv in val("--set").unwrap_or_default().split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            st.put(k, v.parse().unwrap_or(0));
        }
    }
    let s = num("--dpi", 96) as f32 / 96.0;
    let eng = engine::start(250, (16.0 * s).round() as i32);
    let page = PAGES.get(num("--page", 0) as usize).copied().unwrap_or(Page::Settings);
    let mut a = App::new(eng.clone(), st, Page::Processes, s);
    a.load_app_icon();
    let (w, h) = (num("--w", 969), num("--h", 746));
    a.resize(w, h);
    a.go(page);
    a.demo(&val("--do").unwrap_or_default());
    let t = Instant::now();
    let wait = Duration::from_millis(num("--wait", 2500) as u64);
    while t.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(20));
        a.on_snap();
        for j in eng.take_jobs() {
            j(&mut a);
        }
    }
    a.rebuild();
    a.demo(&val("--then").unwrap_or_default());
    a.rebuild();
    a.layout();
    let px = a.render();
    let t = Instant::now();
    a.render();
    println!("frame {:?}", t.elapsed());
    let mut b = Vec::with_capacity(54 + px.len() * 4);
    let n = px.len() as u32 * 4;
    b.extend(b"BM");
    b.extend((54 + n).to_le_bytes());
    b.extend([0; 4]);
    b.extend(54u32.to_le_bytes());
    b.extend(40u32.to_le_bytes());
    b.extend(w.to_le_bytes());
    b.extend((-h).to_le_bytes());
    b.extend([1, 0, 32, 0]);
    b.extend([0; 24]);
    b.extend(px.iter().flat_map(|p| p.to_le_bytes()));
    let _ = std::fs::write(out, b);
}
