//! Window state, layout, painting and input.
use crate::anim::{self, K};
use crate::dialog::{self, Check, Dialog, Part};
use crate::engine::*;
use crate::gfx::*;
use crate::history::{self, HistItem};
use crate::list::*;
use crate::menu::{Menu, MI};
use crate::model::{self, *};
use crate::perfpage::*;
use crate::settings::*;
use crate::sys::actions::Who;
use crate::sys::procs::*;
use crate::sys::services::Ctl;
use crate::sys::{actions, replace, services, startup, users, util::*};
use crate::textbox::*;
use crate::theme::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    None,
    RunTask, EndTask, EndTree, Restart, Eco, SwitchTo, Expand, Collapse, ExpandAll, CollapseAll, Group,
    GoDetails, OpenLoc, Search, Props, GoServices, Debug, Dump, KDumpFull, KDumpStacks, DumpSettings, WaitChain, Virt, Affinity,
    Prio(u32), OnTop, MemPct(bool), DiskPct(bool), NetPct(bool),
    ColToggle(u16), Columns, HideCol(u16), FitCol(u16),
    Copy, ResMon, NetDetails, CpuGraph(u8), Kernel, Summary, View(Res), SideGraphs, GpuSingle(bool), EngineSel(u8, u8),
    OpenApp, ClearHistory, Enable, Disable,
    Disconnect, SignOut, Connect, Message, ManageUsers, ReplaceTm,
    Front, MinWin, MaxWin, SwitchUser, StopChild,
    SvcStart, SvcStop, SvcRestart, OpenServices,
    Speed(u8), Refresh, Theme(u8), StartPage(u8), Reset, Feedback, Exit, Restore, CopyRow, Admin,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Id {
    None,
    Burger,
    Nav(Page),
    Admin,
    Search,
    SearchGo,
    SearchClear,
    Cmd(Cmd),
    More,
    ResetFilter,
    ClearHistory,
    Card(u8),
    Chev(u8),
    Combo(u8),
    SetCheck(u8),
    Link,
}
struct Widget {
    r: Rect,
    id: Id,
    on: bool,
    tip: &'static str,
}
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Bar(bool, i32),
    ColEdge(u16, i32),
    Header(u16, i32),
    /// A press on a row of a big list, which acts when it ends: whether it is the second
    /// of a double click, and the group whose arrow it began on.
    Row(bool, Option<u64>),
    Splitter,
    PerfBar(i32),
    Search,
    Input(usize),
    SetBar(i32),
}
#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Proc,
    Hist,
    Start,
    Users,
    Det,
    Svc,
}
/// Settings page elements, top to bottom.
enum SE {
    Head(&'static str),
    /// `open` is set for expanders, `side` is what the combo box or button at `at` says
    Card { id: u8, glyph: &'static str, title: &'static str, desc: Vec<String>, open: Option<bool>, side: &'static str, at: Rect },
    Check(u8, &'static str, &'static str),
    /// Bottom edge of an expander starting at this y
    End(i32),
    Btn(Cmd, &'static str, &'static str),
}
/// An open combo box list.
struct Drop {
    items: Vec<(&'static str, Cmd)>,
    sel: usize,
    hot: usize,
    r: Rect,
}
/// The open overflow list of the command bar, or its "View" menu.
struct Fly {
    items: Vec<MI>,
    view: bool,
    hot: usize,
    down: bool,
    r: Rect,
    glyphs: Vec<&'static str>,
}
impl Drop {
    /// How far the chosen item is from the middle of the list.
    fn off(&self, s: f32) -> f32 {
        (23.5 + 37.0 * self.sel as f32) * s - self.r.h as f32 / 2.0
    }
    /// The list and its shadow.
    fn area(&self, s: f32) -> Rect {
        let g = (26.0 * s).ceil() as i32;
        self.r.inset(-g, -g, -g, -g)
    }
    fn paint(&self, cx: &mut Cx) {
        let th = cx.th;
        dialog::panel(cx, self.r);
        for (i, (t, _)) in self.items.iter().enumerate() {
            let q = Rect::new(self.r.x + cx.d(6), self.r.y + cx.d(7 + 37 * i as i32), self.r.w - cx.d(12), cx.d(33));
            let sel = i == self.sel;
            if sel || i == self.hot {
                cx.cv.round(q, 3.0 * cx.s, if sel && i != self.hot { th.nav_sel } else { th.nav_hover });
            }
            if sel {
                cx.cv.round(Rect::new(q.x + cx.d(1), q.y + cx.d(9), cx.d(3), cx.d(16)), 1.5 * cx.s, th.accent);
            }
            cx.tx.draw_top(cx.cv, Rect::new(q.x + cx.d(12), q.y + cx.d(6), q.w, cx.d(19)), t, font::X14, th.text, Al::L);
        }
    }
}
impl Fly {
    /// `open` runs from 0 to 1. The View menu grows down from half its height with its
    /// items on the lower edge, the overflow list slides out from under the command bar.
    fn paint(&self, cx: &mut Cx, open: f32) {
        let th = cx.th;
        let hid = (self.r.h as f32 * (1.0 - open) * if self.view { 0.5 } else { 1.0 }).round() as i32;
        let r = Rect { y: self.r.y - hid, ..self.r };
        let (frame, clip) = if self.view { (Rect { h: self.r.h - hid, ..self.r }, cx.cv.clip) } else { (r, Rect { h: i32::MAX / 2, ..self.r }.inset(-cx.d(30), 0, -cx.d(30), 0)) };
        let (tx, s, icons, ipx) = (&mut *cx.tx, cx.s, cx.icons, cx.ipx);
        let clip = if hid == 0 { cx.cv.clip } else { clip };
        cx.cv.with_clip(clip, |cv| {
            let cx = &mut Cx { cv, tx, th, s, icons, ipx };
            dialog::flyout(cx, frame);
            if !self.view {
                cx.cv.round_stroke(frame, 8.0 * cx.s, cx.s, Color(if th.dark { 0x33000000 } else { 0x15000000 }));
            }
            let (tx, inner) = (&mut *cx.tx, if hid == 0 { cx.cv.clip } else { frame });
            cx.cv.with_clip(inner, |cv| self.items(&mut Cx { cv, tx, th, s, icons, ipx }, r));
        });
    }
    fn items(&self, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let l = cx.d(1).max(1);
        for (i, m) in self.items.iter().enumerate() {
            let q = Rect::new(r.x + l, r.y + cx.d(self.top(i)), r.w - 2 * l, cx.d(self.height(i)));
            let (t, cmd, on, tick) = match m {
                MI::Item(t, c, on, tick) | MI::Radio(t, c, on, tick) => (t, Some(*c), *on, *tick),
                MI::Sub(t, _, on) => (t, None, *on, false),
                MI::Sep => {
                    cx.cv.fill(Rect::new(q.x, q.y + cx.d(4), q.w, l), Color(if th.dark { 0x15ffffff } else { 0x0f000000 }));
                    continue;
                }
            };
            if on && i == self.hot {
                let g = if self.view { cx.d(2) } else { 0 };
                let c = if th.dark { [0x0fffffff, 0x0affffff] } else { [0x09000000, 0x06000000] };
                cx.cv.round(Rect::new(q.x + cx.d(4), q.y + g, q.w - cx.d(8), q.h - 2 * g), 4.0 * cx.s, Color(c[self.down as usize]));
            }
            let (ink, dim) = (dialog::ink(th, if on { 0 } else { 3 }), dialog::ink(th, if on { 2 } else { 3 }));
            let (t, key) = t.split_once('\t').unwrap_or((t, ""));
            let x = cx.d(if self.view { 43 } else { 38 });
            cx.tx.draw(cx.cv, Rect::new(q.x + x, q.y, q.w - x, q.h), &t.replace('&', ""), font::X14, ink, Al::L);
            if self.view {
                if tick {
                    cx.tx.draw(cx.cv, Rect::new(q.x + cx.d(15), q.y, cx.d(12), q.h), "\u{E73E}", font::I12, dim, Al::C);
                }
                continue;
            }
            cx.tx.draw(cx.cv, Rect::new(q.x + cx.d(12), q.y, cx.d(16), q.h), self.glyphs[i], font::I16, ink, Al::C);
            let e = Rect::new(q.x, q.y, q.w - cx.d(12), q.h);
            if cmd.is_none() {
                cx.tx.draw(cx.cv, e, "\u{E974}", font::I12, dim, Al::R);
            } else {
                cx.tx.draw(cx.cv, e, key, font::X12, dim, Al::R);
            }
        }
    }
    fn height(&self, i: usize) -> i32 {
        if matches!(self.items[i], MI::Sep) { 9 } else if self.view { 40 } else { 32 }
    }
    fn top(&self, i: usize) -> i32 {
        (0..i).map(|k| self.height(k)).sum::<i32>() + if self.view { 3 } else { 5 }
    }
    fn on(&self, i: usize) -> bool {
        matches!(self.items.get(i), Some(MI::Item(_, _, true, _) | MI::Sub(_, _, true)))
    }
}
/// The change of Task Manager while it is under way.
#[derive(Clone, Copy)]
pub struct Swap {
    /// Turning it on, which takes a while, rather than off.
    pub on: bool,
    pub from: f32,
    pub to: f32,
    pub ms: f32,
    pub since: Instant,
}
impl Swap {
    pub fn new(on: bool) -> Swap {
        Swap { on, from: 0.0, to: 0.0, ms: 1.0, since: Instant::now() }
    }
    pub fn at(&self) -> f32 {
        self.from + (self.to - self.from) * (self.since.elapsed().as_secs_f32() * 1000.0 / self.ms).min(1.0)
    }
}
/// What is closing keeps its last look while it goes.
struct Ghost {
    id: u32,
    layer: Layer,
    r: Rect,
    how: Leave,
}
#[derive(Clone, Copy, PartialEq)]
enum Leave {
    Dialog,
    /// Slides back up under the command bar
    Slide,
    Fade(f32),
}
struct Button {
    glyph: &'static str,
    label: &'static str,
    cmd: Cmd,
    tip: &'static str,
    on: bool,
}
/// Where a command is aimed.
#[derive(Clone)]
pub struct Target {
    pub all: Vec<Who>,
    pub who: Who,
    pub name: String,
    pub image: String,
    pub path: String,
    pub hwnd: Option<isize>,
    /// The row *is* the window, so End task closes just that window.
    pub win_only: bool,
    pub eco: bool,
    /// Efficiency mode is off limits for this process.
    pub no_eco: bool,
    pub kind: u8,
}

/// The text engine, handed to whatever is being drawn and back afterwards.
pub struct Lent(Option<Box<Text>>);
impl std::ops::Deref for Lent {
    type Target = Text;
    fn deref(&self) -> &Text {
        self.0.as_ref().expect("text engine in use")
    }
}
impl std::ops::DerefMut for Lent {
    fn deref_mut(&mut self) -> &mut Text {
        self.0.as_mut().expect("text engine in use")
    }
}

pub type Modal = Box<dyn FnOnce(HWND)>;

pub struct App {
    pub hwnd: HWND,
    pub eng: Arc<Engine>,
    pub st: Settings,
    pub th: Theme,
    pub tx: Lent,
    pub s: f32,
    pub w: i32,
    pub h: i32,
    pub page: Page,
    pub snap: Option<Box<Snap>>,
    pub model: Model,
    lists: [List; 6],
    pub search: TextBox,
    hot: Id,
    down: Id,
    drag: Drag,
    wid: Vec<Widget>,
    overflow: Vec<Cmd>,
    pub dlg: Option<Dialog>,
    drop: Option<Drop>,
    fly: Option<Fly>,
    ghosts: Vec<Ghost>,
    /// Between which heights the rail's selection bar is moving
    pill: (f32, f32),
    pub perf: PerfUi,
    pub modal: Vec<Modal>,
    pub active: bool,
    pub visible: bool,
    pub elevated: bool,
    start: Vec<startup::Item>,
    start_loaded: bool,
    bios: Option<f32>,
    hist: Vec<HistItem>,
    /// App history column totals
    hist_all: [u64; 9],
    /// Processes is ungrouped because another column than the name was clicked
    flat: bool,
    hist_state: u8,
    hist_gen: u32,
    caret: bool,
    pub replaced: replace::State,
    swap: Option<Swap>,
    svc_icon: u32,
    user_icon: u32,
    /// Pictures of the accounts seen, by name; without one it is `user_icon`.
    user_pics: HashMap<String, Option<u32>>,
    app_icon: Option<crate::sys::icons::Pix>,
    icon_px: i32,
    open_users: HashSet<u64>,
    /// Settings expanders, all open to begin with
    cards: [bool; 3],
    set_scroll: i32,
    set_h: i32,
    pub mouse: (i32, i32),
    tip_text: String,
    /// The tip belongs to a XAML control; those show it in a bubble, everything else in a Win32 tooltip.
    tip_xaml: bool,
    bubble: Option<(Rect, Vec<String>)>,
    pub tray: Option<crate::tray::Tray>,
    typed: (u64, String),
    /// Enter is down on a row that may have a window to go to.
    enter: bool,
    dirty: bool,
    buf: Vec<u32>,
    bufdc: Option<(HDC, HBITMAP, *mut u32, i32, i32)>,
}

const RAIL: i32 = 50;
const OPEN: i32 = 240;
const TOP: i32 = 52;

impl App {
    pub fn new(eng: Arc<Engine>, st: Settings, page: Page, s: f32) -> App {
        let tx = Lent(Some(Box::new(Text::new(s).expect("DirectWrite"))));
        let th = Theme::load(st.theme);
        let lists = [
            List::new("processes", PROC_COLS, true, c::NAME, false, &st),
            List::new("history", HISTORY_COLS, true, 1, false, &st),
            List::new("startup", STARTUP_COLS, true, 1, false, &st),
            List::new("users", USER_COLS, true, c::NAME, false, &st),
            List::new("details", DETAIL_COLS, false, 1, false, &st),
            List::new("services", SERVICE_COLS, false, 1, false, &st),
        ];
        let icon_px = (16.0 * s).round() as i32;
        let flat = lists[0].sort != c::NAME;
        App {
            hwnd: HWND::default(), eng, st, th, tx, s, w: 0, h: 0, page, snap: None, model: Model::default(), lists, search: TextBox::default(), hot: Id::None, down: Id::None, drag: Drag::None, wid: Vec::new(),
            overflow: Vec::new(), dlg: None, drop: None, fly: None, ghosts: Vec::new(), pill: (0.0, 0.0), perf: PerfUi::new(), modal: Vec::new(), active: true, visible: true, elevated: actions::is_elevated(), start: Vec::new(), start_loaded: false, bios: None, hist: Vec::new(), hist_all: [0; 9], flat, hist_state: 0, hist_gen: 0, caret: false,
            replaced: replace::State::Off, swap: None, svc_icon: u32::MAX, user_icon: u32::MAX, user_pics: HashMap::new(), app_icon: None, icon_px, open_users: HashSet::new(), cards: [true; 3], set_scroll: 0, set_h: 0, mouse: (-1, -1), tip_text: String::new(), tip_xaml: false, bubble: None, tray: None, typed: (0, String::new()), enter: false,
            dirty: true, buf: Vec::new(), bufdc: None,
        }
    }
    pub fn d(&self, v: i32) -> i32 {
        (v as f32 * self.s).round() as i32
    }
    fn tab(p: Page) -> Option<Tab> {
        Some(match p {
            Page::Processes => Tab::Proc,
            Page::AppHistory => Tab::Hist,
            Page::Startup => Tab::Start,
            Page::Users => Tab::Users,
            Page::Details => Tab::Det,
            Page::Services => Tab::Svc,
            _ => return None,
        })
    }
    fn list(&self) -> Option<&List> {
        Self::tab(self.page).map(|t| &self.lists[t as usize])
    }
    fn list_mut(&mut self) -> Option<&mut List> {
        Self::tab(self.page).map(|t| &mut self.lists[t as usize])
    }

    // ---- geometry ----------------------------------------------------------
    fn chrome(&self) -> bool {
        self.page != Page::Performance || self.perf.summary == 0
    }
    fn nav_w(&self) -> i32 {
        self.d(if self.st.nav_open != 0 { OPEN } else { RAIL })
    }
    fn content(&self) -> Rect {
        if !self.chrome() {
            return Rect::new(0, 0, self.w, self.h);
        }
        let x = self.nav_w();
        let y = self.d(TOP + 1);
        Rect::new(x, y, self.w - x, self.h - y)
    }
    fn body(&self) -> Rect {
        let c = self.content();
        if !self.chrome() {
            return c;
        }
        let h = self.d(if self.page == Page::Settings { 58 } else { 51 });
        Rect::new(c.x, c.y + h, c.w, (c.h - h).max(0))
    }
    fn band(&self) -> i32 {
        match self.page {
            Page::Startup if self.bios.is_some() => self.d(47),
            Page::AppHistory => self.d(56),
            _ => 0,
        }
    }
    /// The filter only exists where there is a list to filter.
    fn searchable(&self) -> bool {
        !matches!(self.page, Page::Performance | Page::Settings)
    }
    pub fn search_rect(&self) -> Rect {
        let w = self.d(328).min(self.w - self.d(200) - self.d(160)).max(self.d(36));
        let x = ((self.w - w) / 2).max(self.d(150)) - if self.w > self.d(700) { self.d(15) } else { 0 };
        Rect::new(x.min(self.w - self.d(146) - w), self.d(10), w, self.d(32))
    }

    // ---- lifecycle ------------------------------------------------------------
    pub fn resize(&mut self, w: i32, h: i32) {
        if (w, h) != (self.w, self.h) {
            (self.w, self.h) = (w, h);
            self.layout();
        }
    }
    pub fn set_scale(&mut self, s: f32) {
        self.s = s;
        self.tx.set_scale(s);
        let (old, px) = (self.icon_px, (16.0 * s).round() as i32);
        if px != old {
            // Icons already loaded are resampled; new ones load at the new size.
            self.eng.icon_px.store(px, std::sync::atomic::Ordering::Relaxed);
            for i in self.eng.icons.lock().unwrap().iter_mut() {
                *i = crate::sys::icons::rescale(i, old, px);
            }
            self.icon_px = px;
            self.load_app_icon();
        }
        self.layout();
        self.inv();
    }
    pub fn inv(&self) {
        self.inv_rect(Rect::new(0, 0, self.w, self.h));
    }
    pub fn inv_rect(&self, r: Rect) {
        if !self.hwnd.is_invalid() && !r.empty() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), Some(&r.win()), false);
            }
        }
    }
    pub fn reload_theme(&mut self) {
        self.th = Theme::load(self.st.theme);
        crate::win::apply_theme(self.hwnd, &self.th);
        self.inv();
    }
    /// Tells the sampler whether processes, or counts over all of them, can be seen.
    pub fn watch(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let on = self.visible && (matches!(self.page, Page::Processes | Page::Details | Page::Users) || self.page == Page::Performance && self.perf.sel == Res::Cpu);
        if self.eng.need_procs.load(Relaxed) != on {
            self.eng.need_procs.store(on, Relaxed);
            if on {
                self.eng.peek();
            }
        }
    }
    fn data_live(&self) -> bool {
        self.visible
    }
    pub fn on_snap(&mut self) {
        // Holding Ctrl freezes the numbers so a row can be read.
        if self.active && self.snap.as_ref().is_some_and(|s| s.rates) && unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0 {
            return;
        }
        let Some(s) = self.eng.snap.lock().unwrap().take() else { return };
        let old = self.snap.replace(s);
        let new = |s: &Snap| match self.page {
            Page::AppHistory | Page::Settings => false,
            // Which of them are running
            Page::Startup => old.as_ref().is_none_or(|o| !Arc::ptr_eq(&o.procs, &s.procs)),
            Page::Services => old.as_ref().is_none_or(|o| !Arc::ptr_eq(&o.services, &s.services)),
            _ => true,
        };
        let new = self.snap.as_ref().is_some_and(|s| new(s));
        if let (Some(t), Some(s)) = (&mut self.tray, &self.snap) {
            t.update(&s.perf, &self.th);
        }
        if new && self.data_live() {
            self.rebuild();
            self.inv_rect(self.body());
            self.sync_commands();
        }
    }
    pub fn on_meta(&mut self) {
        if self.data_live() && matches!(self.page, Page::Processes | Page::Details | Page::Users) {
            self.rebuild();
            self.inv_rect(self.body());
        }
    }
    pub fn rebuild(&mut self) {
        let filter = self.search.str();
        let App { snap: Some(s), model, lists, st, page, open_users, flat, user_pics, eng, icon_px, .. } = self else { return };
        match *page {
            Page::Processes => {
                model.build(s);
                model.rows(s, &mut lists[Tab::Proc as usize], st.group != 0 && !*flat, &filter);
            }
            Page::Details => detail_rows(s, &mut lists[Tab::Det as usize], st, &filter),
            Page::Services => service_rows(s, &mut lists[Tab::Svc as usize], &filter),
            Page::Users => {
                model.build(s);
                user_rows(s, &mut lists[Tab::Users as usize], open_users, &filter, model);
                for u in s.sessions.iter().filter(|u| !user_pics.contains_key(&u.user)).cloned().collect::<Vec<_>>() {
                    user_pics.insert(u.user.clone(), None);
                    let (e, px) = (eng.clone(), *icon_px);
                    eng.job(move || (u.picture(px).map(|p| e.add_icon(p)), u.user), |a, (i, n)| {
                        a.user_pics.insert(n, i);
                        a.inv();
                    });
                }
            }
            Page::Startup => self.start_rows(),
            Page::AppHistory => self.hist_rows(),
            _ => {}
        }
        if self.drag == Drag::None {
            let (x, y) = self.mouse;
            self.hover_at(x, y, false);
        }
    }
    pub fn go(&mut self, p: Page) {
        if self.page == p {
            return;
        }
        let y = |p| self.wid.iter().find(|w| w.id == Id::Nav(p)).map(|w| (w.r.y + (w.r.h - self.d(16)) / 2) as f32);
        if let (Some(a), Some(b)) = (y(self.page), y(p)) {
            let (x, w) = (self.d(5), self.d(3));
            self.pill = (a, b);
            anim::start(K::Pill, 600.0, Rect::new(x, a.min(b) as i32 - 1, w, (a - b).abs() as i32 + self.d(16) + 2));
        }
        anim::forget();
        self.lists.iter_mut().for_each(|l| l.ring = false);
        self.page = p;
        self.eng.need_users.store(p == Page::Users, std::sync::atomic::Ordering::Relaxed);
        self.hot = Id::None;
        if p == Page::Users {
            self.eng.refresh();
        }
        if p == Page::Settings {
            self.replaced = replace::state();
        }
        if p == Page::Startup && !self.start_loaded {
            self.load_startup();
        }
        if p == Page::AppHistory && self.hist_state == 0 {
            self.load_history();
        }
        if matches!(p, Page::Services) && self.svc_icon == u32::MAX {
            let px = self.icon_px;
            self.svc_icon = crate::sys::icons::own(crate::sys::icons::tm::SERVICE, px).map_or(0, |i| self.eng.add_icon(i));
        }
        if p == Page::Users && self.user_icon == u32::MAX {
            let px = self.icon_px;
            self.user_icon = crate::sys::icons::own(crate::sys::icons::tm::USER, px).map_or(0, |i| self.eng.add_icon(i));
        }
        self.rebuild();
        self.layout();
        self.inv();
    }
    fn load_startup(&mut self) {
        self.start_loaded = true;
        self.bios = startup::bios_seconds();
        let (e, px) = (self.eng.clone(), self.icon_px);
        self.eng.job(
            move || {
                let (mut v, pics) = startup::list(px);
                let ids: Vec<u32> = pics.into_iter().map(|p| e.add_icon(p)).collect();
                v.iter_mut().filter(|i| i.icon > 0).for_each(|i| i.icon = ids[i.icon as usize - 1]);
                v
            },
            |a, v| {
                crate::mark("startup apps");
                a.start = v;
                a.rebuild();
                a.sync_commands();
                a.inv();
            },
        );
    }
    fn load_history(&mut self) {
        self.hist_state = 1;
        let since = (self.st.hist_since_hi as u64) << 32 | self.st.hist_since_lo as u64;
        self.hist_gen += 1;
        let (e, px, g) = (self.eng.clone(), self.icon_px, self.hist_gen);
        let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || history::load(g, since as i64, &e, px));
    }
    /// Partial results arrive while the helper walks back through the month.
    pub fn history(&mut self, gen: u32, v: Vec<HistItem>, end: bool) {
        if gen != self.hist_gen {
            return;
        }
        crate::mark(&format!("app history: {} apps, complete {end}", v.len()));
        self.hist = v;
        if end {
            self.hist_state = 2;
        }
        self.rebuild();
        self.inv();
    }
    /// The next step of whatever is moving.
    pub fn frame(&mut self) {
        for r in anim::step() {
            self.inv_rect(r);
        }
        self.ghosts.retain(|g| anim::ms(K::Ghost(g.id)).is_some());
    }
    /// Keeps the look of something that closes, painted by `f` within `r`.
    fn leave(&mut self, r: Rect, how: Leave, f: impl FnOnce(&mut Cx)) {
        let id = self.ghosts.last().map_or(0, |g| g.id + 1);
        let ms = match how {
            Leave::Dialog => 83.0,
            Leave::Slide => 167.0,
            Leave::Fade(ms) => ms,
        };
        let win = Rect::new(0, 0, self.w, self.h);
        let q = r.inset(-self.d(34), -self.d(34), -self.d(34), -self.d(42)).inter(&win);
        if !self.visible || !anim::start(K::Ghost(id), ms, if how == Leave::Dialog { win } else { q }) {
            return;
        }
        let eng = self.eng.clone();
        let icons = eng.icons.lock().unwrap();
        let mut none = Canvas { buf: std::ptr::null_mut(), w: 0, h: 0, oy: 0, clip: Rect::default() };
        let layer = Cx { cv: &mut none, tx: &mut self.tx, th: &self.th, s: self.s, icons: &icons, ipx: self.icon_px }.layer(q, f);
        self.ghosts.push(Ghost { id, layer, r, how });
    }
    fn draw_ghosts(&self, cx: &mut Cx) {
        for g in &self.ghosts {
            let Some(t) = anim::ms(K::Ghost(g.id)) else { continue };
            let (r, h) = (g.r, g.r.h as f32);
            match g.how {
                Leave::Dialog => {
                    let o = 1.0 - t / 83.0;
                    cx.cv.fill(Rect::new(0, 0, self.w, self.h), Color::rgb(0).alpha(0.30 * o));
                    cx.cv.put(&g.layer, Put { scale: 1.0 + 0.05 * anim::ease(anim::OUT, t / 167.0), o, at: mid(r), ..Put::default() });
                }
                Leave::Slide => {
                    let dy = -h * anim::ease(anim::OUT, t / 167.0);
                    cx.cv.with_clip(Rect::new(0, r.y, self.w, self.h), |cv| cv.put(&g.layer, Put { dy, ..Put::default() }));
                }
                Leave::Fade(ms) => cx.cv.put(&g.layer, Put { o: 1.0 - t / ms, ..Put::default() }),
            }
        }
    }
    /// Hands the state of the mouse button to the icons that react to it.
    fn icons(&mut self) {
        for w in self.wid.iter().filter(|w| matches!(w.id, Id::Burger | Id::Nav(Page::Settings) | Id::Combo(_))) {
            anim::press(w.id, self.down == w.id && self.hot == w.id, w.r);
        }
    }
    /// Caret blink and progress animation; false stops the timer.
    pub fn tick(&mut self) -> bool {
        if anim::busy() {
            self.frame();
            return true;
        }
        if self.needs_tick() {
            if let Some(d) = &self.dlg {
                self.inv_rect(d.rect);
            }
            return true;
        }
        let on = self.text_focus();
        let phase = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 530 % 2 == 0;
        if on && phase != self.caret {
            self.caret = phase;
            self.inv_rect(self.search_rect());
            if let Some(d) = &self.dlg {
                self.inv_rect(d.rect);
            }
        }
        on
    }
    /// Scripted state for off-screen renders.
    pub fn demo(&mut self, script: &str) {
        for c in script.split(';') {
            let (k, v) = c.split_once('=').unwrap_or((c, ""));
            let n: i32 = v.parse().unwrap_or(0);
            match k {
                "search" => {
                    self.search.clear();
                    self.search.insert(v);
                    self.filter_changed();
                }
                "sel" => {
                    if let Some(l) = self.list_mut() {
                        if (n as usize) < l.rows.len() {
                            l.select(n as usize, false, false);
                        }
                    }
                }
                // Clicks n times where the mouse is
                "click" => {
                    self.layout();
                    for _ in 0..n.max(1) {
                        let (x, y) = self.mouse;
                        self.mouse_down(x, y, false, false, false);
                        self.mouse_up(x, y);
                    }
                }
                "sort" => {
                    self.sort_by(n as u16);
                }
                "allcols" => {
                    if let Some(l) = self.list_mut() {
                        l.cols.iter_mut().for_each(|c| c.on = true);
                    }
                }
                "hscroll" => {
                    if let Some(l) = self.list_mut() {
                        l.hscroll = n;
                        l.clamp();
                    }
                }
                "scroll" => {
                    if let Some(l) = self.list_mut() {
                        l.scroll = n;
                        l.clamp();
                    }
                    self.set_scroll = n;
                }
                "res" => {
                    if let Some(r) = self.snap.as_ref().and_then(|s| resources(&s.perf).get(n as usize).copied()) {
                        self.perf.sel = r;
                    }
                }
                "summary" => self.perf.summary = n as u8,
                "mouse" => {
                    let (x, y) = v.split_once(',').unwrap_or(("0", "0"));
                    self.layout();
                    self.mouse_move(x.parse().unwrap_or(0), y.parse().unwrap_or(0));
                }
                "key" => _ = self.key(n as u16, false, false, false),
                "expand" => self.cmd(Cmd::ExpandAll),
                "replaced" => self.replaced = replace::State::On,
                "replacing" => self.swap = Some(Swap { from: n as f32 / 1000.0, to: n as f32 / 1000.0, ..Swap::new(v != "undo") }),
                "cards" => self.cards = [n != 0; 3],
                "drop" => self.combo(n as u8),
                "more" => {
                    self.layout();
                    self.more_menu();
                }
                "hot" => self.fly_hot(n as usize),
                "tip" => {
                    // The tip of the n-th control
                    self.layout();
                    let r = self.wid[n as usize].r;
                    self.mouse_move(r.x + r.w / 2, r.y + r.h / 2);
                    self.tip_due();
                }
                // Types into the focused box, then selects it all
                "type" => {
                    v.chars().for_each(|c| self.char(c));
                    self.key(0x41, true, false, false);
                }
                "eco" => self.eco(),
                "columns" => self.columns(),
                "affinity" => self.affinity(),
                "net" => self.net_details(),
                "end" => self.end_task(v == "tree"),
                "dlg" => {
                    // Dialogs that otherwise need something to have happened first
                    let f = "C:\\Temp\\example.DMP".to_string();
                    match n {
                        0 => self.error("", 5),
                        1 => self.error("", 6),
                        2 => self.dump_done("Collecting process memory dump", f),
                        3 => self.dump_wait("Collecting kernel memory dump", "Please wait while the live kernel dump is written to the file."),
                        4 => self.show_dialog(Dialog::new("Collecting kernel memory dump", "The live memory dump was unsuccessful.\n\nMemory dump error code: NTSTATUS 0xC0000001", "Retry", "OK", |_, _| {})),
                        5 => self.show_dialog(Dialog::new("Do you want to end the process tree of example.exe?", "If open programs or processes are associated with this process tree, they will close and you will lose any unsaved data. If you end a system process, it might result in system instability. Are you sure you want to continue?", "End process tree", "Cancel", |_, _| {})),
                        _ => self.error("", 87),
                    }
                }
                "cmd" => self.cmd(match v { "reset" => Cmd::Reset, "message" => Cmd::Message, "connect" => Cmd::Connect, "disconnect" => Cmd::Disconnect, "signout" => Cmd::SignOut, "virt" => Cmd::Virt, "prio" => Cmd::Prio(0x20), _ => Cmd::None }),
                "menu" => {
                    // The menu of row or column n; on Performance, of the graph (0) or the sidebar (1)
                    if self.page == Page::Performance {
                        self.layout();
                        self.render();
                        let want = if n == 0 { PHit::Chart } else { PHit::Side(0) };
                        self.mouse = self.perf.zones.iter().find(|z| z.1 == want).map_or((0, 0), |z| (z.0.x + 9, z.0.y + 9));
                        self.perf_menu();
                    } else {
                        if let Some(l) = self.list_mut().filter(|l| (n as usize) < l.rows.len()) {
                            l.select(n as usize, false, false);
                        }
                        self.popup(self.row_menu(), None);
                    }
                }
                "header" => self.popup(self.header_menu(n as u16), None),
                "inactive" => self.active = false,
                // Remember how everything looks, then show what comes after at a given millisecond.
                "still" => {
                    anim::freeze(n as f32);
                    self.layout();
                    self.render();
                }
                "at" => anim::freeze(n as f32),
                "over" | "hold" => {
                    let at = match v {
                        "burger" => Id::Burger,
                        "gear" => Id::Nav(Page::Settings),
                        "more" => Id::More,
                        "combo" => Id::Combo(0),
                        _ => self.wid.iter().filter(|w| matches!(w.id, Id::Cmd(_)) && w.on).nth(n as usize).map_or(Id::None, |w| w.id),
                    };
                    self.hot = at;
                    self.down = if k == "hold" { at } else { Id::None };
                    self.icons();
                }
                "go" => self.go(PAGES.get(n as usize).copied().unwrap_or(Page::Settings)),
                "tap" => {
                    let id = match v {
                        "more" => Id::More,
                        "burger" => Id::Burger,
                        _ if n >= 200 => Id::SetCheck((n - 200) as u8),
                        _ if n >= 100 => Id::Card((n - 100) as u8),
                        _ => Id::Combo(n as u8),
                    };
                    self.click(id);
                }
                "shut" => {
                    self.fly_close();
                    self.drop_pick(None);
                    self.close_dialog(false);
                }
                "keys" => v.split(',').filter_map(|k| k.parse().ok()).for_each(|k| {
                    self.key(k, false, false, false);
                }),
                "wait" => {
                    self.wait_chain();
                    // The answer normally arrives through the message loop.
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let l = self.eng.take_jobs();
                    l.into_iter().for_each(|f| f(self));
                }
                "report" => {
                    if let Some(s) = &self.snap {
                        println!("{}", self.perf.report(&s.perf, &self.st));
                    }
                }
                "dump-rows" => {
                    if let (Some(l), Some(s)) = (self.list(), self.snap.as_deref()) {
                        for r in l.rows.iter().take(n.max(1) as usize) {
                            println!("{}", l.cols.iter().filter(|c| c.on).map(|c| self.any_cell(r, c.id, s).text.into_owned()).collect::<Vec<_>>().join(" | "));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // ---- startup / history tables ------------------------------------------------
    fn start_rows(&mut self) {
        let f = self.search.str().trim().to_lowercase();
        let (l, start) = (&mut self.lists[Tab::Start as usize], &self.start);
        let k = |i: usize| hash(&format!("{:?}", start[i].src));
        let mut v: Vec<usize> = (0..start.len()).collect();
        l.arrange(&mut v, k, |i| {
            let t = &start[i];
            V::N(match l.sort {
                4 => ["None", "Not measured", "Low", "Medium", "High"].iter().position(|x| *x == t.impact()).unwrap_or(0) as f64,
                6 => t.cost.map_or(-1.0, |c| c.1 as f64),
                7 => t.cost.map_or(-1.0, |c| c.0 as f64),
                9 => t.disabled_time as f64,
                by => return V::S(sort_key(&Self::start_cell(t, by, self.snap.as_deref()).text)),
            })
        });
        let seen = v.iter().map(|&i| k(i)).collect();
        v.retain(|&i| f.is_empty() || start[i].name.to_lowercase().contains(&f) || start[i].publisher.to_lowercase().contains(&f));
        let rows = v.into_iter().map(|i| Row { key: k(i), kind: Kind::Item, expand: None, idx: i as u32, sub: 0 }).collect();
        l.set_rows(rows, seen);
    }
    fn hist_rows(&mut self) {
        let f = self.search.str().trim().to_lowercase();
        let all = self.st.all_history != 0;
        let (l, h) = (&mut self.lists[Tab::Hist as usize], &self.hist);
        let mut v: Vec<usize> = (0..h.len()).filter(|&i| all || h[i].packaged).collect();
        for c in 2..=5u16 {
            self.hist_all[c as usize] = v.iter().map(|&i| h[i].value(c)).sum();
        }
        l.arrange(&mut v, |i| hash(&h[i].id), |i| if l.sort == 1 { V::S(sort_key(&h[i].name)) } else { V::N(h[i].value(l.sort) as f64) });
        let seen = v.iter().map(|&i| hash(&h[i].id)).collect();
        v.retain(|&i| f.is_empty() || h[i].name.to_lowercase().contains(&f));
        l.set_rows(v.into_iter().map(|i| Row { key: hash(&h[i].id), kind: Kind::Item, expand: None, idx: i as u32, sub: 0 }).collect(), seen);
    }
    fn start_cell(i: &startup::Item, id: u16, snap: Option<&Snap>) -> Cell {
        match id {
            1 => Cell { text: i.name.clone().into(), icon: Some(i.icon), ..Default::default() },
            2 => i.publisher.clone().into(),
            3 => if i.enabled { "Enabled" } else { "Disabled" }.into(),
            4 => i.impact().into(),
            5 => i.kind.into(),
            6 => i.cost.map_or(String::new(), |c| format!("{} MB", commas1(c.1 as f64 / 1048576.0))).into(),
            7 => i.cost.map_or(String::new(), |c| format!("{} ms", commas(c.0))).into(),
            8 => if snap.is_some_and(|s| s.procs.iter().any(|p| !i.path.is_empty() && p.st.path.eq_ignore_ascii_case(&i.path))) { "Running" } else { "" }.into(),
            9 => if i.disabled_time > 0 { short_date(&local_time(i.disabled_time)) } else { String::new() }.into(),
            _ => i.command.clone().into(),
        }
    }

    // ---- commands -------------------------------------------------------------------
    pub fn target(&self) -> Option<Target> {
        let s = self.snap.as_ref()?;
        let l = self.list()?;
        let key = *l.sel.last()?;
        let r = *l.rows.iter().find(|r| r.key == key)?;
        let of = |p: &Proc| Target { all: vec![Who::of(p)], who: Who::of(p), name: proc_title(p), image: p.st.image.clone(), path: p.st.path.clone(), hwnd: s.wins.iter().find(|w| w.pid == p.pid).map(|w| w.hwnd), win_only: false, eco: p.eco, no_eco: eco_denied(p), kind: 1 };
        match self.page {
            Page::Users => s.procs.get((r.sub & 0x3fff_ffff) as usize).filter(|p| r.sub >> 30 == 1 && !p.pseudo()).map(of),
            Page::Processes => {
                let g = self.model.groups.get(r.idx as usize)?;
                let sub = (r.sub & 0x3fff_ffff) as usize;
                let m = s.procs.get(g.main)?;
                if m.pseudo() {
                    return None;
                }
                if r.sub >> 30 == 1 {
                    return s.procs.get(sub).map(|p| Target { kind: g.kind, ..of(p) });
                }
                let mut t = of(m);
                t.kind = g.kind;
                t.name = g.title.rsplit_once(" (").filter(|x| x.1.trim_end_matches(')').bytes().all(|b| b.is_ascii_digit())).map_or(g.title.as_str(), |x| x.0).to_string();
                t.eco = g.eco;
                t.all = g.procs.iter().rev().filter_map(|&i| s.procs.get(i)).map(Who::of).collect();
                t.hwnd = g.wins.first().map(|w| w.hwnd);
                if r.sub >> 30 == 2 {
                    t.hwnd = g.wins.get(sub).map(|w| w.hwnd);
                    t.name = g.wins.get(sub).map(|w| w.title.clone()).unwrap_or_default();
                    t.win_only = true;
                }
                Some(t)
            }
            Page::Details => {
                let p = s.procs.get(r.idx as usize).filter(|p| !p.pseudo())?;
                let mut t = of(p);
                t.name = p.st.image.clone();
                t.all = l.sel.iter().filter_map(|k| l.rows.iter().find(|r| r.key == *k)).filter_map(|r| s.procs.get(r.idx as usize)).filter(|p| !p.pseudo()).map(Who::of).collect();
                Some(t)
            }
            Page::Startup => {
                let i = self.start.get(r.idx as usize)?;
                Some(Target { all: vec![], who: Who::default(), name: i.name.clone(), image: i.path.rsplit('\\').next().unwrap_or("").into(), path: i.path.clone(), hwnd: None, win_only: false, eco: false, no_eco: true, kind: 0 })
            }
            Page::Services => {
                let v = s.services.get(r.idx as usize)?;
                Some(Target { all: vec![], who: Who { pid: v.pid, born: 0 }, name: v.name.clone(), image: v.display.clone(), path: String::new(), hwnd: None, win_only: false, eco: false, no_eco: true, kind: 0 })
            }
            _ => None,
        }
    }
    fn sel_row(&self) -> Option<Row> {
        let l = self.list()?;
        let k = *l.sel.last()?;
        l.rows.iter().find(|r| r.key == k).copied()
    }
    fn sel_start(&self) -> Option<&startup::Item> {
        self.start.get(self.sel_row()?.idx as usize).filter(|_| self.page == Page::Startup)
    }
    fn sel_svc(&self) -> Option<&services::Service> {
        self.snap.as_ref()?.services.get(self.sel_row()?.idx as usize).filter(|_| self.page == Page::Services)
    }
    fn sel_hist(&self) -> Option<&HistItem> {
        self.hist.get(self.sel_row()?.idx as usize).filter(|_| self.page == Page::AppHistory)
    }
    /// (name, display name) of a service listed under its process
    fn sel_child_svc(&self) -> Option<(String, String)> {
        let r = self.sel_row().filter(|r| self.page == Page::Processes && r.kind == Kind::Child && r.sub >> 30 == 3)?;
        self.model.groups.get(r.idx as usize)?.services.get((r.sub & 0x3fff_ffff) as usize).cloned()
    }
    fn sel_user(&self) -> Option<&users::Session> {
        let r = self.sel_row()?;
        self.snap.as_ref()?.sessions.get(r.idx as usize).filter(|_| self.page == Page::Users && r.sub == 0)
    }
    fn buttons(&self) -> (Vec<Button>, Vec<MI>) {
        let b = |glyph, label, cmd, tip, on| Button { glyph, label, cmd, tip, on };
        let mut v = vec![b("\u{EFDA}", "Run new task", Cmd::RunTask, "Create a new task", true)];
        let mut m: Vec<MI> = Vec::new();
        let t = self.target();
        let end = |t: &Option<Target>| {
            if t.as_ref().is_some_and(|t| t.image.eq_ignore_ascii_case("explorer.exe") && !t.win_only) {
                b("\u{E777}", "Restart task", Cmd::Restart, "Restart the selected process", true)
            } else {
                b(if self.page == Page::Details { "\u{F140}" } else { "\u{E733}" }, "End task", Cmd::EndTask, "Terminate the selected process", t.is_some())
            }
        };
        match self.page {
            Page::Processes => {
                let any = self.snap.is_some();
                v.push(end(&t));
                v.push(b("\u{EC0A}", "Efficiency mode", Cmd::Eco, "Efficiency mode will limit resources used by the process", t.as_ref().is_some_and(|t| !t.win_only && !t.no_eco && t.all.len() == 1)));
                m.extend([
                    MI::sub("&View", vec![MI::check("&Group by type", Cmd::Group, self.grouped()), MI::item("&Expand all", Cmd::ExpandAll, any), MI::item("&Collapse all", Cmd::CollapseAll, any)]),
                ]);
            }
            Page::Performance => m.extend([
                MI::item("&Copy\tCtrl+C", Cmd::Copy, true),
                MI::Sep,
                MI::item("&Resource Monitor", Cmd::ResMon, true),
            ]),
            Page::AppHistory => {
                m.push(MI::item("&Open app", Cmd::OpenApp, self.sel_row().is_some()));
            }
            Page::Startup => {
                let i = self.sel_start();
                v.push(b("\u{F78C}", "Enable", Cmd::Enable, "Enable the selected app to run on startup", i.is_some_and(|i| !i.enabled)));
                v.push(b("\u{E733}", "Disable", Cmd::Disable, "Disable the selected app from running at startup", i.is_some_and(|i| i.enabled)));
                v.push(b("\u{E679}", "Properties", Cmd::Props, "Open properties dialog for the selected app", i.is_some()));
                m.extend([MI::item("Open file &location", Cmd::OpenLoc, i.is_some()), MI::item("Search o&nline", Cmd::Search, i.is_some())]);
            }
            Page::Users => {
                v.push(b("\u{F69B}", "Disconnect", Cmd::Disconnect, "Log off the selected user", self.sel_user().is_some()));
                v.push(b("\u{E716}", "Manage user accounts", Cmd::ManageUsers, "Open the Settings page to manage user accounts", true));
                m.extend([MI::item("&Open file location", Cmd::OpenLoc, t.is_some()), MI::item("Search on&line", Cmd::Search, t.is_some())]);
            }
            Page::Details => {
                v.push(end(&t));
                m.push(MI::item("Propert&ies", Cmd::Props, t.as_ref().is_some_and(|t| !t.path.is_empty())));
            }
            Page::Services => {
                let x = self.sel_svc();
                v.push(b("\u{E768}", "Start", Cmd::SvcStart, "Start the selected service", x.is_some_and(|x| matches!(x.state, 1 | 3 | 6 | 7))));
                v.push(b("\u{E71A}", "Stop", Cmd::SvcStop, "Stop the selected service", x.is_some_and(|x| x.state == 4 && x.accepts & 1 != 0)));
                v.push(b("\u{E777}", "Restart", Cmd::SvcRestart, "Restart the selected service", x.is_some_and(|x| x.state == 4 && x.accepts & 1 != 0)));
                v.push(b("\u{E7C5}", "Open Services", Cmd::OpenServices, "Open the Services management tool", true));
                m.extend([
                    MI::item("Go to &details", Cmd::GoDetails, x.is_some_and(|x| x.pid != 0)),
                    MI::item("Search o&nline", Cmd::Search, x.is_some()),
                ]);
            }
            Page::Settings => v.clear(),
        }
        (v, m)
    }
    /// Whether the command bar draws a separator after this button.
    fn sep_after(&self, c: Cmd) -> bool {
        c == Cmd::RunTask || c == Cmd::ManageUsers || c == Cmd::SvcRestart
    }
    fn sync_commands(&mut self) {
        let old: Vec<(Id, bool)> = self.wid.iter().map(|w| (w.id, w.on)).collect();
        self.layout();
        if old.iter().ne(self.wid.iter().map(|w| (w.id, w.on)).collect::<Vec<_>>().iter()) {
            let c = self.content();
            self.inv_rect(Rect::new(c.x, c.y, c.w, self.d(51)));
        }
    }

    // ---- layout -----------------------------------------------------------------------
    pub fn layout(&mut self) {
        let mut w: Vec<Widget> = Vec::with_capacity(32);
        self.overflow.clear();
        let body = self.body();
        let band = self.band();
        let s = self.s;
        if self.chrome() {
            let nw = self.nav_w() - self.d(10);
            w.push(Widget { r: Rect::new(self.d(5), self.d(58), self.d(40), self.d(36)), id: Id::Burger, on: true, tip: if self.st.nav_open != 0 { "Close Navigation" } else { "Open Navigation" } });
            for (i, p) in PAGES.iter().enumerate() {
                w.push(Widget { r: Rect::new(self.d(5), self.d(98 + 40 * i as i32), nw, self.d(36)), id: Id::Nav(*p), on: true, tip: p.title() });
            }
            let mut y = self.h - self.d(43);
            w.push(Widget { r: Rect::new(self.d(5), y, nw, self.d(36)), id: Id::Nav(Page::Settings), on: true, tip: "Settings" });
            if !self.elevated {
                y -= self.d(40);
                if y > self.d(98 + 40 * 7) {
                    w.push(Widget { r: Rect::new(self.d(5), y, nw, self.d(36)), id: Id::Admin, on: true, tip: "Run as administrator" });
                }
            }
            let sr = self.search_rect();
            if self.searchable() {
                w.push(Widget { r: sr, id: Id::Search, on: true, tip: "Type a name, publisher, or PID to search" });
                w.push(Widget { r: Rect::new(sr.x, sr.y, self.d(40), sr.h), id: Id::SearchGo, on: true, tip: "Search" });
            }
            if self.searchable() && !self.search.text.is_empty() {
                w.push(Widget { r: Rect::new(sr.r() - self.d(36), sr.y + self.d(4), self.d(30), self.d(24)), id: Id::SearchClear, on: true, tip: "Clear" });
            }
            // Command bar, right aligned; what does not fit goes into "...".
            let c = self.content();
            let (btns, menu) = self.buttons();
            let title_w = self.tx.width(self.page.title(), font::X14S) as i32 + self.d(40);
            let widths: Vec<i32> = btns.iter().map(|b| (48.5 * s + self.tx.width(b.label, font::X12)).round() as i32).collect();
            let sep = self.d(5);
            let mut n = btns.len();
            let more_w = self.d(44);
            let avail = c.w - title_w - self.d(5);
            let mut more = !menu.is_empty();
            let seps: Vec<i32> = btns.iter().map(|b| if self.sep_after(b.cmd) { sep } else { 0 }).collect();
            let need = |n: usize, more: bool| widths[..n].iter().chain(&seps[..n]).sum::<i32>() + if more { more_w } else { 0 };
            while n > 0 && need(n, more) > avail {
                n -= 1;
                more = true;
            }
            let mut x = c.r() - self.d(5) - need(n, more);
            for (i, b) in btns.iter().enumerate() {
                if i < n {
                    w.push(Widget { r: Rect::new(x, c.y + self.d(4), widths[i], self.d(41)), id: Id::Cmd(b.cmd), on: b.on, tip: b.tip });
                    x += widths[i] + seps[i];
                } else {
                    self.overflow.push(b.cmd);
                }
            }
            if more {
                w.push(Widget { r: Rect::new(x, c.y + self.d(4), more_w, self.d(41)), id: Id::More, on: true, tip: "See more" });
            }
            if self.page == Page::AppHistory {
                let tw = self.tx.width("Delete usage history", font::UI).ceil() as i32;
                w.push(Widget { r: Rect::new(body.x + self.d(16), body.y + self.d(29), tw, self.d(18)), id: Id::ClearHistory, on: true, tip: "" });
            }
        }
        if let Some(t) = Self::tab(self.page) {
            // The table starts one pixel inside the pane.
            self.lists[t as usize].place(Rect::new(body.x + 1, body.y + band, body.w - 1, body.h - band), s);
            if self.lists[t as usize].rows.is_empty() && !self.search.text.is_empty() {
                let bw = self.d(96);
                w.push(Widget { r: Rect::new(body.x + (body.w - bw) / 2, body.y + band + self.d(190), bw, self.d(32)), id: Id::ResetFilter, on: true, tip: "" });
            }
        }
        self.wid = w;
        if self.page == Page::Settings {
            self.layout_settings();
        }
        let win = Rect::new(0, 0, self.w, self.h);
        if let Some(dl) = &mut self.dlg {
            dl.layout(&mut self.tx, win, s);
        }
    }

    fn set_page(&self) -> [(&'static str, Vec<(u8, &'static str, &'static str, &'static str, &'static [(u8, &'static str, &'static str)])>); 3] {
        // (section, [(card, glyph, title, description, [(check box, label, tooltip)])])
        [
            ("Appearance", vec![(0, "\u{E790}", "App theme", "Select which app theme to display", &[])]),
            (
                "General",
                vec![
                    (1, "\u{EB3B}", "Default start page", "Specify which page is visible when launching Task Manager", &[]),
                    (2, "\u{EC49}", "Real time update speed", "Choose how often to update the system resource usage report", &[]),
                    (
                        3,
                        "\u{EE40}",
                        "Window management",
                        "Specify default Task Manager window behavior",
                        &[
                            (0, "Always on top", "Always show Task Manager on top of other open windows"),
                            (1, "Minimize on use", "Minimize the Task Manager window when switch-to is used on the selected app"),
                            (2, "Hide when minimized", "Minimize the Task Manager window to the system tray"),
                        ],
                    ),
                    (
                        4,
                        "\u{E71D}",
                        "Other options",
                        "Show full account name, show history for all processes, confirmation dialog settings",
                        &[
                            (3, "Show full account name", "Display full account name in the Users page"),
                            (4, "Show history for all processes", "Display history for all processes for which there is data available without filtering by store apps"),
                            (5, "Ask me before applying Efficiency mode", "Display confirmation dialog before applying Efficiency mode"),
                        ],
                    ),
                    (8, "\u{E8AB}", "Replace Task Manager", "Open this app instead of Task Manager", &[]),
                ],
            ),
            (
                "Advanced",
                vec![(
                    5,
                    "\u{EEA0}",
                    "Live kernel memory dump options",
                    "Abort if insufficient memory, capture Hypervisor pages, include nonessential pages, capture user pages",
                    &[
                        (6, "Abort if insufficient memory", "Abort live kernel memory dump request if there is not sufficient memory availability"),
                        (7, "Capture Hypervisor pages", "Include Hypervisor pages in a full live kernel memory dump"),
                        (8, "Include nonessential pages", "Include nonessential Hypervisor pages in a full live kernel memory dump"),
                        (9, "Capture user pages", "Include user-mode pages in a live kernel memory dump"),
                    ],
                )],
            ),
        ]
    }
    /// What the settings page holds and where; also measures it for scrolling.
    fn set_flow(&mut self) -> Vec<(Rect, SE)> {
        let b = self.body();
        let s = self.s;
        let d = |v: i32| (v as f32 * s).round() as i32;
        // The page has a one pixel border on its left.
        let room = b.w - d(49);
        let cw = room.min(d(1250));
        let x = b.x + d(25) + (room - cw) / 2;
        let y0 = b.y - self.set_scroll;
        let mut y = y0;
        let mut v = Vec::new();
        for (sec, cards) in self.set_page() {
            v.push((Rect::new(x, y, cw, d(19)), SE::Head(sec)));
            y += d(29);
            for (id, glyph, title, desc, checks) in cards {
                let open = match id { 3 => Some(self.cards[0]), 4 => Some(self.cards[1]), 5 => Some(self.cards[2]), _ => None };
                let side = match id {
                    0 => ["Use system setting", "Light", "Dark"][self.st.theme.min(2) as usize],
                    1 => PAGES[self.st.start_page.min(6) as usize].title(),
                    2 => ["High", "Normal", "Low", "Paused"][self.st.speed.min(3) as usize],
                    8 if self.swap.is_some() => "Restoring",
                    8 if self.replaced == replace::State::On => "Restore",
                    8 => "Replace",
                    _ => "",
                };
                let side_w = self.side_w(id, side);
                let tw = cw - d(70 + 1) - if open.is_some() { d(44) } else { d(32 + 16 + 16) + side_w };
                let desc = self.tx.wrap_lines(desc, font::X12, tw.max(d(60)));
                let h = d((19 + 16 * desc.len() as i32 + if id == 5 { 20 } else { 0 } + 30).max(69));
                let top = y;
                let at = Rect::new(x + cw - d(33) - side_w, y + (h - d(32) + 1) / 2, side_w, d(32));
                v.push((Rect::new(x, y, cw, h), SE::Card { id, glyph, title, desc, open, side, at }));
                y += h;
                if open == Some(true) {
                    for (i, l, t) in checks {
                        v.push((Rect::new(x, y, cw, d(48)), SE::Check(*i, l, t)));
                        y += d(49);
                    }
                    y += d(1);
                    v.push((Rect::new(x, top + h, cw, y - top - h), SE::End(top)));
                }
                y += d(8);
            }
            y += d(14);
        }
        for (t, c, l, tip) in [("Reset settings", Cmd::Reset, "Reset all settings to default", "Reset back to the default settings"), ("Feedback", Cmd::Feedback, "Send feedback", "Send feedback on Task Manager through Feedback Hub")] {
            v.push((Rect::new(x, y, cw, d(19)), SE::Head(t)));
            let w = self.tx.width(l, font::X14).ceil() as i32 + d(24);
            v.push((Rect::new(x, y + d(36), w, d(32)), SE::Btn(c, l, tip)));
            y += d(29 + 7 + 32 + 14);
        }
        self.set_h = y - y0 + d(83);
        v
    }
    /// Width of the combo box or button on the right of a settings card.
    fn side_w(&mut self, id: u8, t: &str) -> i32 {
        if id == 8 && self.swap.as_ref().is_some_and(|w| w.on) {
            return self.d(140);
        }
        let w = self.tx.width(t, font::X14).ceil() as i32;
        if id == 8 { w + self.d(24) } else { (w + self.d(50)).max(self.d(130)) }
    }
    /// The installer has got to its next step.
    pub fn swap_step(&mut self, to: usize, ms: isize) {
        if let Some(w) = self.swap.as_mut().filter(|w| w.on) {
            let from = w.at();
            *w = Swap { from, to: (to.min(1000) as f32 / 1000.0).max(from), ms: ms.clamp(1, 60_000) as f32, since: Instant::now(), ..*w };
            crate::win::swap_timer(self.hwnd);
            self.layout();
            self.inv();
        }
    }
    /// Moves the bar on; a timer is enough for something this slow.
    pub fn swap_tick(&mut self) -> bool {
        if self.swap.is_some() && self.page == Page::Settings {
            for (_, e) in self.set_flow() {
                if let SE::Card { id: 8, at, .. } = e {
                    self.inv_rect(at);
                }
            }
        }
        self.swap.is_some()
    }
    fn check_val(&mut self, i: u8) -> &mut u32 {
        let s = &mut self.st;
        match i {
            0 => &mut s.on_top, 1 => &mut s.min_on_use, 2 => &mut s.hide_min, 3 => &mut s.full_name, 4 => &mut s.all_history, 5 => &mut s.ask_eco, 6 => &mut s.dump_abort, 7 => &mut s.dump_hv, 8 => &mut s.dump_noness, _ => &mut s.dump_user,
        }
    }
    fn layout_settings(&mut self) {
        let b = self.body();
        self.set_flow();
        self.set_scroll = self.set_scroll.min(self.set_h - b.h).max(0);
        for (r, e) in self.set_flow() {
            let (q, id, tip) = match e {
                SE::Card { id, open: Some(o), .. } => {
                    self.wid.push(Widget { r: r.inter(&b), id: Id::Card(id), on: true, tip: "" });
                    if id == 5 {
                        let w = self.tx.width("Learn more", font::X12).ceil() as i32 + self.d(4);
                        self.wid.push(Widget { r: Rect::new(r.x + self.d(70), r.b() - self.d(35), w, self.d(20)).inter(&b), id: Id::Link, on: true, tip: "" });
                    }
                    (Rect::new(r.r() - self.d(41), r.y + (r.h - self.d(32) + 1) / 2, self.d(32), self.d(32)), Id::Chev(id), if o { "Hide all settings" } else { "Show all settings" })
                }
                SE::Card { id, at, .. } => (at, if id == 8 { Id::Cmd(Cmd::ReplaceTm) } else { Id::Combo(id) }, ""),
                SE::Check(i, l, t) => {
                    let w = (self.tx.width(l, font::X14).ceil() as i32 + self.d(28)).max(self.d(120));
                    (Rect::new(r.x + self.d(64), r.y + self.d(8), w, self.d(32)), Id::SetCheck(i), t)
                }
                SE::Btn(c, _, t) => (r, Id::Cmd(c), t),
                _ => continue,
            };
            let on = match id {
                Id::SetCheck(8) => self.st.dump_hv != 0,
                Id::Cmd(Cmd::Reset) => !self.st.is_default(),
                Id::Cmd(Cmd::ReplaceTm) => self.swap.is_none(),
                _ => true,
            };
            self.wid.push(Widget { r: q.inter(&b), id, on, tip });
        }
    }

    // ---- painting -----------------------------------------------------------------------
    pub fn paint(&mut self, hdc: HDC, dirty: Rect) {
        let dirty = dirty.inter(&Rect::new(0, 0, self.w, self.h));
        anim::clock();
        // A band buffer keeps memory flat no matter how large the window is.
        let bh = self.h.min((3 << 18) / self.w.max(1)).max(64);
        let need = self.bufdc.is_none_or(|b| b.3 < self.w || b.4 < bh || b.3 > self.w + 256 || b.4 > bh * 2 + 64);
        if need {
            self.free_buf();
            unsafe {
                let mut bi = BITMAPINFO::default();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: self.w, biHeight: -bh, biPlanes: 1, biBitCount: 32, ..Default::default() };
                let mut p = std::ptr::null_mut();
                let dc = CreateCompatibleDC(Some(hdc));
                let Ok(bm) = CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut p, None, 0) else { return };
                SelectObject(dc, bm.into());
                self.bufdc = Some((dc, bm, p as *mut u32, self.w, bh));
            }
        }
        let Some((dc, _, p, bw, bh)) = self.bufdc else { return };
        let mut y = dirty.y;
        while y < dirty.b() {
            let h = bh.min(dirty.b() - y);
            let clip = Rect::new(dirty.x, y, dirty.w, h);
            let mut cv = Canvas { buf: p, w: bw, h: bh, oy: y, clip };
            self.draw(&mut cv);
            unsafe {
                let _ = GdiFlush();
                let _ = BitBlt(hdc, clip.x, y, clip.w, h, Some(dc), clip.x, 0, SRCCOPY);
            }
            y += h;
        }
        self.tx.tidy();
    }
    pub fn free_buf(&mut self) {
        if let Some((dc, bm, ..)) = self.bufdc.take() {
            unsafe {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bm.into());
            }
        }
        self.buf = Vec::new();
        self.tx.trim();
    }
    /// Off-screen render used for README images and layout checks.
    pub fn render(&mut self) -> Vec<u32> {
        let mut b = vec![0u32; (self.w * self.h) as usize];
        let mut cv = Canvas { buf: b.as_mut_ptr(), w: self.w, h: self.h, oy: 0, clip: Rect::new(0, 0, self.w, self.h) };
        let m = std::mem::replace(&mut self.th.mica, false);
        self.draw(&mut cv);
        self.th.mica = m;
        b
    }

    pub fn draw(&mut self, cv: &mut Canvas) {
        // Measured first: from here on only what draws has the text engine.
        let flow = if self.page == Page::Settings { self.set_flow() } else { Vec::new() };
        let Some(mut tx) = self.tx.0.take() else { return };
        self.draw_with(cv, &mut tx, flow);
        self.tx.0 = Some(tx);
    }
    fn draw_with(&mut self, cv: &mut Canvas, tx: &mut Text, flow: Vec<(Rect, SE)>) {
        let win_h = self.hwnd;
        let icons = self.eng.clone();
        let icons = icons.icons.lock().unwrap();
        let th = self.th.clone();
        let win = Rect::new(0, 0, self.w, self.h);
        cv.set(win, if th.mica { Color::CLEAR } else { th.base });
        if !th.mica && !win_h.is_invalid() && self.chrome() {
            // DWM paints the caption buttons underneath us.
            cv.set(Rect::new(self.w - self.d(146), 0, self.d(146), self.d(32)), Color::CLEAR);
        }
        let mut cx = Cx { cv, tx, th: &th, s: self.s, icons: &icons, ipx: self.icon_px };
        let cx = &mut cx;
        if self.chrome() {
            self.draw_title(cx);
            self.draw_nav(cx);
            let (c, l) = (self.content(), cx.d(1).max(1));
            if self.page == Page::Settings {
                // No pane here, just its outline on the bare window and a title that stays put.
                let (l8, edge) = (cx.d(8) + l, Color::rgb(0).alpha(0.1));
                cx.cv.with_clip(Rect::new(c.x - l, c.y - l, l8, l8), |cv| cv.round_stroke(Rect::new(c.x - l, c.y - l, l8 * 4, l8 * 4), l8 as f32, l as f32, edge));
                cx.cv.fill(Rect::new(c.x - l + l8, c.y - l, c.w, l), edge);
                cx.cv.fill(Rect::new(c.x - l, c.y - l + l8, l, cx.d(50) - l8 + l), edge);
                let b = self.body();
                let x = b.x + cx.d(24) + ((b.w - cx.d(49) - cx.d(1250)) / 2).max(0);
                let base = c.y + cx.d(6) + cx.tx.metrics(font::X20S).0.round() as i32;
                cx.tx.run(cx.cv, x as f32 + 0.5 * cx.s, base, "Settings", font::X20S, th.text);
            } else {
                self.draw_header(cx);
            }
            cx.cv.fill(Rect::new(c.x - l, c.y + cx.d(50), l, c.h), Color::rgb(0).alpha(0.1));
        }
        let b = self.body();
        if cx.cv.visible(b) {
            let clip = b;
            cx.cv.with_clip(clip, |cv| {
                let mut c2 = Cx { cv, tx: cx.tx, th: &th, s: cx.s, icons: &icons, ipx: cx.ipx };
                self.draw_body(&mut c2, b, flow);
            });
        }
        self.draw_ghosts(cx);
        self.draw_drop(cx);
        self.draw_fly(cx);
        if let Some(d) = &mut self.dlg {
            let t = anim::ms(K::Dialog);
            let o = t.map_or(1.0, |t| (t / 83.0).min(1.0));
            cx.cv.fill(win, Color::rgb(0).alpha(0.30 * o));
            if let Some(t) = t {
                let q = d.rect.inset(-cx.d(34), -cx.d(34), -cx.d(34), -cx.d(42)).inter(&win);
                if cx.cv.visible(q.inset(-q.w / 32, -q.h / 32, -q.w / 32, -q.h / 32)) {
                    let l = cx.layer(q, |cx| d.paint(cx));
                    cx.cv.put(&l, Put { scale: 1.05 - 0.05 * anim::ease(anim::OUT, t / 250.0), o, at: mid(d.rect), ..Put::default() });
                }
            } else {
                d.paint(cx);
            }
        }
        if let Some((r, l)) = &self.bubble {
            match anim::ms(K::Bubble) {
                Some(t) => {
                    let q = r.inset(-cx.d(8), -cx.d(8), -cx.d(8), -cx.d(8));
                    let l = cx.layer(q, |cx| draw_bubble(cx, *r, l));
                    cx.cv.put(&l, Put { o: t / 167.0, ..Put::default() });
                }
                None => draw_bubble(cx, *r, l),
            }
        }
    }
    fn draw_title(&mut self, cx: &mut Cx) {
        let th = cx.th;
        if let Some(p) = &self.app_icon {
            cx.cv.image(cx.d(19), cx.d(16), cx.ipx, cx.ipx, p, 1.0);
        }
        let col = if self.active { th.text } else { th.text.alpha(0.6) };
        let sr = self.search_rect();
        cx.tx.draw(cx.cv, Rect::new(cx.d(57), 0, (sr.x - cx.d(60)).max(0), cx.d(54)), "Task Manager", font::X12, col, Al::L);
        if !self.searchable() {
            return;
        }
        let hot = matches!(self.hot, Id::Search | Id::SearchGo | Id::SearchClear);
        let rad = 4.0 * cx.s;
        if self.search.focus {
            dialog::input_box(cx, sr, true, false);
        } else {
            cx.cv.round(sr, rad, if hot { th.ctl_hover } else { th.ctl });
            cx.cv.round_stroke(sr, rad, cx.s, th.ctl_line.alpha(0.4));
        }
        cx.tx.draw(cx.cv, Rect::new(sr.x + cx.d(13), sr.y, cx.d(16), sr.h), "\u{E721}", font::I12, th.text, Al::C);
        let clear = !self.search.text.is_empty();
        let tr = Rect::new(sr.x + cx.d(47), sr.y, sr.w - cx.d(if clear { 47 + 40 } else { 47 + 8 }), sr.h);
        if tr.w > 20 {
            self.search.paint(cx, tr, font::X14, "Type a name, publisher, or PID to search", th.dim);
        }
        if clear {
            let r = Rect::new(sr.r() - cx.d(36), sr.y + cx.d(4), cx.d(30), cx.d(24));
            if self.hot == Id::SearchClear {
                cx.cv.round(r, rad, th.nav_hover);
            }
            cx.tx.draw(cx.cv, r, "\u{E711}", font::I10, th.dim, Al::C);
        }
    }
    fn draw_nav(&mut self, cx: &mut Cx) {
        let th = cx.th;
        let open = self.st.nav_open != 0;
        let moving = anim::ms(K::Pill);
        for w in &self.wid {
            let (glyph, label, sel) = match w.id {
                Id::Burger => ("\u{E700}", "", false),
                Id::Nav(p) => (
                    match p {
                        Page::Processes => "\u{ECAA}",
                        Page::Performance => "\u{E9D9}",
                        Page::AppHistory => "\u{E81C}",
                        Page::Startup => "\u{EC4A}",
                        Page::Users => "\u{E716}",
                        Page::Details => "\u{E8FD}",
                        Page::Services => "\u{EA86}",
                        Page::Settings => "\u{E713}",
                    },
                    p.title(),
                    self.page == p,
                ),
                Id::Admin => ("\u{E7EF}", "Run as administrator", false),
                _ => continue,
            };
            if !cx.cv.visible(w.r) {
                continue;
            }
            let hot = self.hot == w.id;
            if sel || hot {
                cx.cv.round(w.r, 4.0 * cx.s, if sel && hot { th.ctl_hover } else { th.nav_sel });
            }
            if sel && moving.is_none() {
                let h = cx.d(16);
                cx.cv.round(Rect::new(w.r.x, w.r.y + (w.r.h - h) / 2, cx.d(3), h), 1.5 * cx.s, th.accent);
            }
            let g = Rect::new(w.r.x, w.r.y, cx.d(40), w.r.h);
            match w.id {
                // The animated hamburger rests on slightly tighter bars than its font glyph.
                Id::Burger => {
                    let t = cx.d(1).max(1);
                    let b = 0.65 * t as f32 + anim::burger() * cx.s;
                    let (x0, x1) = ((g.x + cx.d(12)) as f32 + b, (g.x + cx.d(28)) as f32 - b);
                    for (y, a) in [(13, 0.88), (17, 0.25), (18, 0.63), (22, 0.88)] {
                        for y in g.y + cx.d(y)..g.y + cx.d(y) + t {
                            for x in x0 as i32..=x1 as i32 {
                                let part = (x1.min(x as f32 + 1.0) - x0.max(x as f32)).clamp(0.0, 1.0);
                                cx.cv.px(x, y, th.text.alpha(a), part);
                            }
                        }
                    }
                }
                Id::Nav(Page::Settings) if anim::gear(w.id) != 0.0 => {
                    // Turned from twice the size to stay crisp.
                    let q = Rect { w: 2 * g.w, h: 2 * g.h, ..g };
                    let f = Font { px: 2.0 * font::I15.px, ..font::I15 };
                    let l = cx.layer(q, |cx| cx.tx.draw(cx.cv, q, glyph, f, th.text.alpha(0.95), Al::C));
                    let (at, big, small) = (l.center(), mid(q), mid(g));
                    let to = |a: f32, b: f32, s: f32| s + (a - b) / 2.0 - a;
                    cx.cv.put(&l, Put { dx: to(at.0, big.0, small.0), dy: to(at.1, big.1, small.1), scale: 0.5, deg: anim::gear(w.id), at, ..Put::default() });
                }
                Id::Nav(Page::Settings) => cx.tx.draw(cx.cv, g, glyph, font::I15, th.text.alpha(0.95), Al::C),
                _ => cx.tx.draw(cx.cv, g, glyph, font::I16, th.text, Al::C),
            }
            if open && !label.is_empty() {
                cx.tx.draw(cx.cv, Rect::new(w.r.x + cx.d(44), w.r.y, w.r.w - cx.d(48), w.r.h), label, font::X14, th.text, Al::L);
            }
        }
        if let Some(t) = moving {
            let (y0, y1) = anim::pill(self.pill.0, self.pill.1, cx.d(16) as f32, t);
            cx.cv.roundf(cx.d(5) as f32, y0, cx.d(3) as f32, y1 - y0, 1.5 * cx.s, th.accent);
        }
    }
    fn draw_header(&mut self, cx: &mut Cx) {
        let th = cx.th;
        let c = self.content();
        let hr = Rect::new(c.x, c.y, c.w, cx.d(50));
        if !cx.cv.visible(hr) {
            return;
        }
        // The pane is outlined by a faint shadow line on its top and left.
        let l = cx.d(1).max(1);
        let edge = Color::rgb(0).alpha(0.1);
        let rad = 8.0 * cx.s;
        cx.cv.round4(Rect::new(c.x - l, c.y - l, c.w + l, cx.d(50) + l), [rad + l as f32, 0.0, 0.0, 0.0], edge);
        cx.cv.round4(hr, [rad, 0.0, 0.0, 0.0], th.bg);
        let settings = self.page == Page::Settings;
        cx.tx.draw(cx.cv, Rect::new(c.x + cx.d(if settings { 24 } else { 16 }), c.y, c.w, cx.d(50)), self.page.title(), font::X14S, th.text, Al::L);
        let l = cx.d(1).max(1);
        cx.cv.fill(Rect::new(c.x, c.y + cx.d(49), c.w, l), th.line);
        let (btns, _) = self.buttons();
        for w in &self.wid {
            let r = w.r;
            let hot = self.hot == w.id && w.on;
            match w.id {
                Id::Cmd(cmd) if !settings => {
                    let Some(b) = btns.iter().find(|b| b.cmd == cmd) else { continue };
                    let bg = if !hot { Color::CLEAR } else if self.down == w.id { th.nav_hover.alpha(0.6) } else { th.nav_hover };
                    let bg = anim::fill(K::Id(w.id), bg, r);
                    cx.cv.round(r, 4.0 * cx.s, bg);
                    let col = if w.on { th.text } else { th.disabled };
                    cx.tx.draw(cx.cv, Rect::new(r.x + cx.d(12), r.y, cx.d(16), r.h), b.glyph, font::I16, col, Al::C);
                    cx.tx.draw(cx.cv, Rect::new(r.x + cx.d(36), r.y, r.w, r.h), b.label, font::X12, col, Al::L);
                    if self.sep_after(cmd) {
                        cx.cv.round(Rect::new(r.r() + cx.d(2), c.y + cx.d(9), l, cx.d(30)), 0.0, th.line);
                        for y in [cx.d(8), cx.d(39)] {
                            cx.cv.fill(Rect::new(r.r() + cx.d(2), c.y + y, l, l), th.line.alpha(0.7));
                        }
                    }
                }
                Id::More => {
                    let c = anim::fill(K::Id(w.id), if hot { th.nav_hover } else { Color::CLEAR }, r);
                    cx.cv.round(r, 4.0 * cx.s, c);
                    cx.tx.draw(cx.cv, Rect::new(r.x, r.y + cx.d(1), r.w, r.h), "\u{E712}", font::I20, th.text, Al::C);
                }
                _ => {}
            }
        }
    }
    fn draw_body(&mut self, cx: &mut Cx, b: Rect, flow: Vec<(Rect, SE)>) {
        let th = cx.th;
        match self.page {
            Page::Performance => {
                if let Some(s) = &self.snap {
                    self.perf.paint(cx, b, &s.perf, &self.st);
                } else {
                    cx.cv.fill(b, th.bg);
                }
                return;
            }
            Page::Settings => return self.draw_settings(cx, flow),
            _ => {}
        }
        let band = self.band();
        if band > 0 {
            cx.cv.fill(Rect::new(b.x, b.y, b.w, band), th.bg);
            if self.page == Page::Startup {
                if let Some(v) = self.bios {
                    let r = Rect::new(b.x, b.y, b.w - cx.d(16), band);
                    cx.tx.draw(cx.cv, r, &format!("Last BIOS time:  {v:.1} seconds"), font::UI, th.text, Al::R);
                }
            } else {
                let since = (self.st.hist_since_hi as u64) << 32 | self.st.hist_since_lo as u64;
                let t = history::since(since as i64);
                let who = if self.st.all_history != 0 { "current user and system accounts" } else { "current user account" };
                let msg = format!("Resource usage since {} for {who}.", short_date(&local_time(t)));
                cx.tx.draw(cx.cv, Rect::new(b.x + cx.d(16), b.y + cx.d(9), b.w, cx.d(18)), &msg, font::UI, th.text, Al::L);
                let hot = self.hot == Id::ClearHistory;
                cx.tx.draw(cx.cv, Rect::new(b.x + cx.d(16), b.y + cx.d(29), b.w, cx.d(18)), "Delete usage history", font::UI, if hot { th.accent.alpha(0.8) } else { th.accent }, Al::L);
            }
        }
        let Some(t) = Self::tab(self.page) else { return };
        let App { lists, snap, model, st, start, hist, hist_all, svc_icon, user_icon, user_pics, .. } = self;
        let l = &mut lists[t as usize];
        let sn = snap.as_deref();
        let perf = sn.map(|s| &s.perf);
        let rates = sn.is_some_and(|s| s.rates);
        let mut tot = |id: u16| perf.map_or((String::new(), false), |p| totals(id, p, rates));
        let mut cell = |r: &Row, id: u16| -> Cell {
            match (t, sn) {
                (Tab::Start, _) => start.get(r.idx as usize).map_or(Cell::default(), |i| Self::start_cell(i, id, sn)),
                (Tab::Hist, _) => hist.get(r.idx as usize).map_or(Cell::default(), |i| i.cell(id, hist_all.get(id as usize).copied().unwrap_or(0))),
                (Tab::Proc, Some(s)) => model.cell(r, id, s, st, cx_th(&th)),
                (Tab::Users, Some(s)) => user_cell(s, model, r, id, st, cx_th(&th), s.sessions.get(r.idx as usize).and_then(|u| *user_pics.get(&u.user)?).or(Some(*user_icon))),
                (Tab::Det, Some(s)) => s.procs.get(r.idx as usize).map_or(Cell::default(), |p| detail_cell(p, id, s, st)),
                (Tab::Svc, Some(s)) => service_cell(s, r, id, Some(*svc_icon)),
                _ => Cell::default(),
            }
        };
        l.lit = self.active && !self.search.focus;
        l.paint(cx, &mut tot, &mut cell);
        if l.rows.is_empty() {
            let lr = l.rect;
            let sc = cx.s;
            let d = move |v: i32| (v as f32 * sc).round() as i32;
            let r = |y: i32, h: i32| Rect::new(lr.x + d(20), lr.y + d(y), lr.w - d(40), d(h));
            if !self.search.text.is_empty() {
                cx.tx.draw(cx.cv, r(110, 28), "No filter results", font::X20S, th.text, Al::C);
                cx.tx.draw(cx.cv, r(146, 20), "Try typing in a different name, publisher, or PID to filter.", font::X14, th.dim, Al::C);
                if let Some(w) = self.wid.iter().find(|w| w.id == Id::ResetFilter) {
                    dialog::button(cx, K::Id(w.id), w.r, "Reset filter", false, true, self.hot == w.id, self.down == w.id, false);
                }
            } else if self.page == Page::Startup && !self.start.is_empty() || self.page == Page::AppHistory && self.hist_state == 2 {
                cx.tx.draw(cx.cv, r(8, 15), if self.page == Page::Startup { "There are no startup items to display" } else { "No data available" }, font::UI, th.label, Al::C);
            }
        }
    }
    fn draw_settings(&mut self, cx: &mut Cx, flow: Vec<(Rect, SE)>) {
        let mut flow = flow.into_iter().peekable();
        while let Some((r, e)) = flow.next() {
            let fresh = match e {
                SE::Card { id, open: Some(true), .. } => anim::ms(K::Card(id)),
                _ => None,
            };
            self.draw_se(cx, r, e);
            // The options of a card that was just opened drop into place (PopInThemeAnimation).
            if let Some(t) = fresh {
                let mut v = Vec::new();
                while let Some(x) = flow.next_if(|x| matches!(x.1, SE::Check(..) | SE::End(_))) {
                    v.push(x);
                }
                let q = v.iter().fold(r, |a, x| Rect { h: x.0.b() - a.y, ..a }).inset(0, r.h, 0, 0);
                let l = cx.layer(q, |cx| v.into_iter().for_each(|(r, e)| self.draw_se(cx, r, e)));
                let dy = -50.0 * cx.s * (1.0 - anim::ease(anim::THEME, t / 367.0));
                cx.cv.put(&l, Put { dy, o: (t - 83.0) / 83.0, ..Put::default() });
            }
        }
        if let Some(t) = self.set_thumb().filter(|_| self.body().has(self.mouse.0, self.mouse.1) || self.drag != Drag::None) {
            bar_thumb(cx, t, false, t.x <= self.mouse.0, 2);
        }
    }
    fn draw_se(&mut self, cx: &mut Cx, r: Rect, e: SE) {
        let th = cx.th;
        let (l, rad) = (cx.d(1).max(1), 4.0 * cx.s);
        let sec = dialog::ink(th, 2);
        if cx.cv.visible(r) {
            match e {
                SE::Head(t) => cx.tx.draw_top(cx.cv, r, t, font::X14S, th.text, Al::L),
                SE::Card { id, glyph, title, desc, open, side, at: q } => {
                    let k = if open == Some(true) { 0.0 } else { 1.0 };
                    let inner = rad - l as f32;
                    cx.cv.round4(r.inset(l, l, l, l), [inner, inner, inner * k, inner * k], th.card);
                    if k == 0.0 {
                        cx.cv.with_clip(r.inset(0, 0, 0, l), |cv| cv.round_stroke(r.inset(0, 0, 0, -r.h), rad, l as f32, th.card_line));
                        cx.cv.fill(Rect::new(r.x, r.b() - l, r.w, l), th.card_line);
                    } else {
                        cx.cv.round_stroke(r, rad, l as f32, th.card_line);
                    }
                    cx.tx.draw(cx.cv, Rect::new(r.x + cx.d(25), r.y + (r.h - cx.d(20)) / 2 + l, cx.d(20), cx.d(20)), glyph, font::I20, th.text, Al::C);
                    let n = desc.len() as i32;
                    let tall = cx.d(19 + 16 * n + if id == 5 { 20 } else { 0 });
                    let (x, w) = (r.x + cx.d(70), r.w);
                    let mut y = r.y + (r.h - tall) / 2;
                    cx.tx.draw_top(cx.cv, Rect::new(x, y, w, cx.d(19)), title, font::X14, th.text, Al::L);
                    y += cx.d(19);
                    for t in &desc {
                        cx.tx.draw_top(cx.cv, Rect::new(x, y, w, cx.d(16)), t, font::X12, sec, Al::L);
                        y += cx.d(16);
                    }
                    if id == 5 {
                        if let Some(w) = self.wid.iter().find(|w| w.id == Id::Link) {
                            dialog::link(cx, Rect::new(x, y, w.r.w, cx.d(20)), "Learn more", font::X12, self.hot == Id::Link, self.down == Id::Link);
                        }
                    }
                    let i = if open.is_some() { Id::Chev(id) } else if id == 8 { Id::Cmd(Cmd::ReplaceTm) } else { Id::Combo(id) };
                    let (hot, down) = (self.hot == i, self.down == i);
                    if let Some(o) = open {
                        let q = Rect::new(r.r() - cx.d(41), r.y + (r.h - cx.d(32) + 1) / 2, cx.d(32), cx.d(32));
                        dialog::chevron(cx, K::Id(i), q, o, hot, down);
                    } else if let Some(w) = self.swap.as_ref().filter(|w| id == 8 && w.on) {
                        dialog::progress(cx, q, w.at());
                    } else if id == 8 {
                        dialog::button(cx, K::Id(i), q, side, false, self.swap.is_none(), hot, down, false);
                    } else {
                        dialog::combo(cx, q, side, hot, down, anim::chevron(i));
                    }
                }
                SE::Check(i, t, _) => {
                    cx.cv.fill(r.inset(l, 0, l, 0), th.card);
                    let v = *self.check_val(i) != 0;
                    let id = Id::SetCheck(i);
                    let on = i != 8 || self.st.dump_hv != 0;
                    dialog::checkbox(cx, K::Id(id), Rect::new(r.x + cx.d(64), r.y + cx.d(8), r.w - cx.d(72), cx.d(32)), t, v, self.hot == id, self.down == id, on);
                }
                SE::End(top) => cx.cv.with_clip(r, |cv| cv.round_stroke(Rect::new(r.x, top, r.w, r.b() - top), rad, l as f32, th.card_line)),
                SE::Btn(c, t, _) => {
                    let id = Id::Cmd(c);
                    let on = self.wid.iter().any(|w| w.id == id && w.on);
                    dialog::button(cx, K::Id(id), r, t, false, on, self.hot == id, self.down == id, false);
                }
            }
        }
    }
    fn draw_drop(&self, cx: &mut Cx) {
        let Some(p) = &self.drop else { return };
        let t = anim::ms(K::Drop);
        dialog::drop_shadow(cx, p.r, t.map_or(1.0, anim::drop_shadow));
        let clip = t.map_or(cx.cv.clip, |t| {
            let (a, b) = anim::split(p.r.h as f32, p.off(cx.s), t);
            let (a, b) = ((a.round() as i32).max(0), (b.round() as i32).min(p.r.h));
            Rect { y: p.r.y + a, h: b - a, ..p.r }
        });
        let (tx, th, s, icons, ipx) = (&mut *cx.tx, cx.th, cx.s, cx.icons, cx.ipx);
        cx.cv.with_clip(clip, |cv| p.paint(&mut Cx { cv, tx, th, s, icons, ipx }));
    }
    fn draw_fly(&self, cx: &mut Cx) {
        if let Some(p) = &self.fly {
            p.paint(cx, anim::ms(K::Fly).map_or(1.0, |t| anim::ease(anim::OUT, t / 250.0)));
        }
    }
    fn fly_icon(&self, c: Cmd) -> &'static str {
        match c {
            Cmd::Copy => "\u{E8C8}",
            Cmd::ResMon => "\u{EC48}",
            Cmd::GoDetails => "\u{E8FD}",
            Cmd::Search => "\u{F78B}",
            Cmd::OpenLoc => "\u{ED25}",
            Cmd::OpenServices => "\u{E7C5}",
            _ => self.buttons().0.iter().find(|b| b.cmd == c).map_or("", |b| b.glyph),
        }
    }
    fn set_thumb(&self) -> Option<Rect> {
        let b = self.body();
        if self.set_h <= b.h || b.h <= 0 {
            return None;
        }
        let h = (b.h * b.h / self.set_h).max(self.d(30));
        Some(Rect::new(b.r() - self.d(14), b.y + (b.h - h) * self.set_scroll / (self.set_h - b.h), self.d(12), h))
    }

    // ---- input ----------------------------------------------------------------------------
    fn widget_at(&self, x: i32, y: i32) -> Option<&Widget> {
        self.wid.iter().rev().find(|w| w.r.has(x, y))
    }
    /// Is this point part of the draggable caption?
    pub fn caption(&self, x: i32, y: i32) -> u32 {
        if !self.chrome() {
            return if y < self.d(24) && self.perf.hit(x, y) == PHit::Pane { HTCAPTION } else { HTCLIENT };
        }
        if y < self.d(TOP) && self.dlg.is_none() {
            if x < self.d(45) && y > self.d(8) {
                return HTSYSMENU;
            }
            if !self.searchable() || !self.search_rect().has(x, y) {
                return HTCAPTION;
            }
        }
        HTCLIENT
    }
    fn hover_at(&mut self, x: i32, y: i32, paint: bool) {
        let mut tip = String::new();
        if let Some(d) = &mut self.dlg {
            let h = d.hit(x, y, self.s);
            tip += d.tip(h);
            if h != d.hot {
                d.hot = h;
                let r = d.rect;
                self.inv_rect(r);
            }
            self.tip_xaml = true;
            self.set_tip(tip);
            return;
        }
        let (id, wt) = self.widget_at(x, y).map_or((Id::None, ""), |w| (w.id, w.tip));
        tip += wt;
        if id != self.hot {
            let old = self.hot;
            self.hot = id;
            for w in &self.wid {
                if w.id == old || w.id == id {
                    self.inv_rect(w.r.inset(-4, -4, -4, -4));
                }
            }
        }
        if self.page == Page::Performance {
            let h = if id == Id::None { self.perf.hit(x, y) } else { PHit::None };
            if h != self.perf.hover {
                self.perf.hover = h;
                if paint {
                    self.inv_rect(self.body());
                }
            }
            if let Some(t) = self.perf.tip(x, y) {
                tip = t.into();
            }
        }
        let mut inv = Vec::new();
        if let Some(l) = self.list_mut() {
            let h = if id == Id::None { l.hit(x, y) } else { Hit::None };
            let row = match h { Hit::Row(i, _) | Hit::Expander(i) => Some(i), _ => None };
            let hc = match h { Hit::Header(c) => Some(c), _ => None };
            let hb = matches!(h, Hit::VBar | Hit::HBar);
            if row != l.hover {
                for r in [row, l.hover].into_iter().flatten().filter(|&r| r < l.rows.len()) {
                    inv.push(l.span_rect(r));
                }
                l.hover = row;
            }
            let hot = match h { Hit::Expander(i) => Some(i), _ => None };
            if hot != l.hot {
                inv.extend([hot, l.hot].into_iter().flatten().filter(|&r| r < l.rows.len()).map(|r| l.row_rect(r)));
                l.hot = hot;
            }
            if hc != l.hover_col || hb != l.hover_bar {
                l.hover_col = hc;
                l.hover_bar = hb;
                inv.push(l.rect);
            }
            if let Some(c) = hc {
                tip = l.def(c).tip.into();
            }
        }
        if let (Some(l), Page::Processes) = (self.list(), self.page) {
            if let Hit::Row(i, c::STATUS) = l.hit(x, y) {
                let r = l.rows[i];
                if let Some(g) = self.model.groups.get(r.idx as usize).filter(|_| r.kind == Kind::Item) {
                    if g.eco && !g.suspended {
                        tip = if g.procs.len() > 1 { "This process group is in efficiency mode to limit resources used by the process." } else { "This process is in efficiency mode to limit resources used by the process." }.into();
                    } else if g.suspended {
                        tip = if g.procs.len() > 1 { "This UWP process group is suspending processes to improve system performance" } else { "This UWP process is suspended to improve system performance" }.into();
                    }
                }
            }
        }
        for r in inv {
            self.inv_rect(r);
        }
        self.icons();
        self.tip_xaml = tip == wt;
        self.set_tip(tip);
    }
    fn set_tip(&mut self, t: String) {
        if t != self.tip_text {
            self.tip_text = t.clone();
            self.hide_bubble();
            crate::win::tip(self.hwnd, t, self.tip_xaml);
        }
    }
    fn hide_bubble(&mut self) {
        if let Some((r, l)) = self.bubble.take() {
            let g = self.d(8);
            self.inv_rect(r.inset(-g, -g, -g, -g));
            self.leave(r, Leave::Fade(167.0), |cx| draw_bubble(cx, r, &l));
        }
    }
    /// The tip's timer fired. Returns whether a bubble opened, or None when a Win32 tooltip is due.
    pub fn tip_due(&mut self) -> Option<bool> {
        if !self.tip_xaml {
            return None;
        }
        if self.bubble.is_some() || self.tip_text.is_empty() {
            self.hide_bubble();
            return Some(false);
        }
        let w = self.d(300);
        let l = self.tx.wrap_lines(&self.tip_text, font::X12, w);
        let w = l.iter().map(|t| self.tx.width(t, font::X12).ceil() as i32).max().unwrap_or(0) + self.d(20);
        let h = self.d(16 * l.len() as i32 + 16);
        let (x, y) = self.mouse;
        let up = y - self.d(20) - h;
        let r = Rect::new((x - w / 2).min(self.w - w).max(0), if up < 0 { y + self.d(20) } else { up }, w, h);
        self.bubble = Some((r, l));
        let g = self.d(8);
        anim::start(K::Bubble, 167.0, r.inset(-g, -g, -g, -g));
        self.inv_rect(r.inset(-g, -g, -g, -g));
        Some(true)
    }
    pub fn mouse_move(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        let s = self.s;
        if self.fly.is_some() {
            return self.fly_hot(self.fly_at(x, y));
        }
        if self.drop.is_some() {
            let i = self.drop_at(x, y);
            if let Some(p) = self.drop.as_mut().filter(|p| i.is_some_and(|i| i != p.hot)) {
                p.hot = i.unwrap_or(0);
                let r = p.r;
                self.inv_rect(r);
            }
            return;
        }
        match self.drag {
            Drag::Bar(h, off) => {
                if let Some(l) = self.list_mut() {
                    l.drag_to(x, y, off, h);
                    let r = l.rect;
                    self.inv_rect(r);
                }
            }
            Drag::ColEdge(id, last) => {
                let dx = x - last;
                if dx.abs() as f32 >= s {
                    self.drag = Drag::ColEdge(id, x);
                    if let Some(l) = self.list_mut() {
                        l.resize(id, dx);
                        let r = l.rect;
                        self.inv_rect(r);
                    }
                }
            }
            Drag::Header(id, x0) => {
                let far = (x - x0).abs() > self.d(8);
                if let Some(l) = self.list_mut() {
                    if (far || l.drag_col.is_some()) && id != l.defs[0].id {
                        l.drag_col = Some((id, x));
                        l.move_col(id, x);
                        let r = l.rect;
                        self.inv_rect(r);
                    }
                }
            }
            Drag::Splitter => {
                let b = self.body();
                self.perf.side_w = (((x - b.x) as f32 / s) as i32 + 4).clamp(41, ((b.w as f32 / s) as i32 - 40).max(41));
                self.inv_rect(b);
            }
            Drag::PerfBar(y0) => {
                self.drag = Drag::PerfBar(y);
                if let Some(sn) = &self.snap {
                    self.perf.wheel(i32::MAX, (y0 - y) * 2, s, &sn.perf);
                }
                self.inv_rect(self.body());
            }
            Drag::SetBar(off) => {
                let b = self.body();
                if let Some(t) = self.set_thumb() {
                    self.set_scroll = ((y - off - b.y) as i64 * (self.set_h - b.h) as i64 / (b.h - t.h).max(1) as i64).clamp(0, (self.set_h - b.h) as i64) as i32;
                    self.layout();
                    self.inv_rect(b);
                }
            }
            Drag::Search => {
                let r = self.search_rect();
                let App { search, tx, .. } = self;
                search.click(tx, (x - r.x) as f32 - 47.0 * s, font::X14, true);
                self.inv_rect(r);
            }
            Drag::Input(i) => {
                if let Some(d) = &mut self.dlg {
                    let r = d.input_rect(i, s);
                    d.inputs[i].1.click(&mut self.tx, (x - r.x) as f32 - 11.0 * s, font::X14, true);
                    self.inv_rect(r);
                }
            }
            Drag::None | Drag::Row(..) => self.hover_at(x, y, true),
        }
    }
    pub fn mouse_leave(&mut self) {
        if self.drag == Drag::None {
            self.mouse_move(-1, -1);
        }
    }
    pub fn cursor(&self) -> PCWSTR_ {
        let (x, y) = self.mouse;
        if self.dlg.as_ref().is_some_and(|d| matches!(d.hit(x, y, self.s), Part::Input(_))) {
            return IDC_IBEAM;
        }
        if self.dlg.is_some() {
            return IDC_ARROW;
        }
        match self.drag {
            Drag::ColEdge(..) | Drag::Splitter => return IDC_SIZEWE,
            _ => {}
        }
        match self.widget_at(x, y).map(|w| w.id) {
            Some(Id::Search) => return IDC_IBEAM,
            Some(Id::ClearHistory) => return IDC_HAND,
            Some(_) => return IDC_ARROW,
            None => {}
        }
        if self.page == Page::Performance && self.perf.hit(x, y) == PHit::Splitter {
            return IDC_SIZEWE;
        }
        if matches!(self.list().map(|l| l.hit(x, y)), Some(Hit::Edge(_))) {
            return IDC_SIZEWE;
        }
        IDC_ARROW
    }
    fn blur(&mut self) {
        if self.search.focus {
            self.search.focus = false;
            self.inv_rect(self.search_rect());
        }
    }
    pub fn mouse_down(&mut self, x: i32, y: i32, double: bool, shift: bool, ctrl: bool) {
        self.mouse = (x, y);
        FOCUS.with(|f| f.set(false));
        if let Some(l) = self.list_mut() {
            l.head = None;
            l.relayout();
        }
        let s = self.s;
        self.hide_bubble();
        let i = self.fly_at(x, y);
        if let Some(p) = &mut self.fly {
            if !p.r.has(x, y) {
                return self.fly_close();
            }
            p.down = true;
            p.hot = i;
            let r = p.r;
            return self.inv_rect(r);
        }
        if self.drop.as_ref().is_some_and(|p| !p.r.has(x, y)) {
            return self.drop_pick(None);
        }
        if self.drop.is_some() {
            return;
        }
        if let Some(d) = &mut self.dlg {
            let h = d.hit(x, y, s);
            d.down = h;
            if let Part::Input(i) = h {
                let r = d.input_rect(i, s);
                d.inputs.iter_mut().enumerate().for_each(|(k, t)| t.1.focus = k == i);
                d.inputs[i].1.click(&mut self.tx, (x - r.x) as f32 - 11.0 * s, font::X14, shift);
                self.drag = Drag::Input(i);
            }
            let r = d.rect;
            self.inv_rect(r);
            return;
        }
        let id = self.widget_at(x, y).filter(|w| w.on).map_or(Id::None, |w| w.id);
        if id == Id::Search {
            self.search.focus = true;
            let r = self.search_rect();
            let App { search, tx, .. } = self;
            search.click(tx, (x - r.x) as f32 - 47.0 * s, font::X14, shift);
            if double {
                self.search.all();
            }
            self.drag = Drag::Search;
            self.inv_rect(r);
            return;
        }
        if self.widget_at(x, y).is_some() {
            self.down = id;
            self.hot = id;
            self.icons();
            self.unring();
            if id != Id::SearchClear && id != Id::SearchGo {
                self.blur();
            }
            self.inv_rect(Rect::new(x - self.d(200), y - self.d(40), self.d(400), self.d(80)));
            return;
        }
        self.blur();
        if self.page == Page::Settings {
            if let Some(t) = self.set_thumb().filter(|t| t.has(x, y)) {
                self.drag = Drag::SetBar(y - t.y);
            }
            return;
        }
        if self.page == Page::Performance {
            let Some(sn) = &self.snap else { return };
            match self.perf.hit(x, y) {
                PHit::Side(i) => {
                    if let Some(r) = resources(&sn.perf).get(i) {
                        self.perf.sel = *r;
                        self.perf.scroll = 0;
                    }
                    if double {
                        self.perf.summary = if self.perf.summary == 2 { 0 } else { 2 };
                        self.layout();
                        self.inv();
                    }
                }
                PHit::Splitter => self.drag = Drag::Splitter,
                PHit::Bar => self.drag = Drag::PerfBar(y),
                PHit::Engine(k) => self.engine_menu(k),
                PHit::Chart | PHit::Pane | PHit::SideBg if double => self.cmd(Cmd::Summary),
                _ => {}
            }
            self.inv_rect(self.body());
            return;
        }
        let multi = self.page == Page::Details;
        let Some(l) = self.list_mut() else { return };
        let lr = l.rect;
        match l.hit(x, y) {
            Hit::Header(c) => self.drag = Drag::Header(c, x),
            Hit::Edge(c) if double => self.cmd(Cmd::FitCol(c)),
            Hit::Edge(c) => self.drag = Drag::ColEdge(c, x),
            Hit::Expander(i) => self.drag = Drag::Row(double, Some(l.rows[i].key)),
            Hit::Row(..) if l.big => self.drag = Drag::Row(double, None),
            Hit::Row(i, _) => l.select(i, ctrl && multi, shift && multi),
            Hit::VBar => {
                if let Some(o) = l.grab(x, y, false) {
                    self.drag = Drag::Bar(false, o);
                }
            }
            Hit::HBar => {
                if let Some(o) = l.grab(x, y, true) {
                    self.drag = Drag::Bar(true, o);
                }
            }
            Hit::Empty if !l.big => l.sel.clear(),
            Hit::Empty => self.drag = Drag::Row(double, None),
            Hit::None => {
                l.set_ring(false);
            }
        }
        self.inv_rect(lr);
        self.sync_commands();
    }
    /// Clicks and tells whether the focus border shows.
    #[cfg(test)]
    pub fn try_click(&mut self, x: i32, y: i32) -> bool {
        self.mouse_down(x, y, false, false, false);
        self.mouse_up(x, y);
        self.list().is_some_and(|l| l.ring)
    }
    /// Where row `i` of the list begins, and the space right of its columns.
    #[cfg(test)]
    pub fn spots(&self, i: usize) -> Option<(crate::list::Row, i32, i32, i32)> {
        let l = self.list()?;
        let c = l.col_rects();
        Some((*l.rows.get(i)?, l.row_rect(i).y + 10, c[0].1, c.last()?.1 + c.last()?.2 + 10))
    }
    /// The mouse button came up over a big list. Whichever row it is over then counts.
    fn row_up(&mut self, x: i32, y: i32, double: bool, arrow: Option<u64>) {
        let Some(l) = self.list() else { return };
        let (i, on) = match l.hit(x, y) {
            Hit::Row(i, _) if l.rows[i].kind != Kind::Group => (i, false),
            Hit::Expander(i) => (i, true),
            // Beside the rows: they stay as they are, without the border.
            _ => return self.unring(),
        };
        let stuck = self.stuck(i);
        let Some(l) = self.list_mut() else { return };
        let r = l.rows[i];
        l.press(i, double, stuck);
        // Nor does it stay around what an arrow opens or closes.
        let arrow = on && arrow == Some(r.key);
        l.set_ring(!arrow);
        let enter = double && r.kind == Kind::Child && l.sel == [r.key];
        if arrow || !on && double && r.expand.is_some() {
            self.toggle_row(i, None);
        }
        self.inv_rect(self.body());
        self.sync_commands();
        if enter && self.switchable() {
            self.cmd(Cmd::SwitchTo);
        }
    }
    fn unring(&mut self) {
        if self.list_mut().is_some_and(|l| l.ring && l.set_ring(false)) {
            self.inv_rect(self.body());
        }
    }
    /// Whether row `i` is in a group that does not respond. Such a group only goes as a whole.
    fn stuck(&self, i: usize) -> bool {
        self.page == Page::Processes && self.list().and_then(|l| l.rows.get(i)).and_then(|r| self.model.groups.get(r.idx as usize)).is_some_and(|g| g.hung)
    }
    /// The rows lose their focus border along with the focus, and do not get it back with it.
    pub fn settle(&mut self) {
        let kept = self.active && !self.search.focus && self.dlg.is_none();
        if !kept {
            self.unring();
        }
    }
    fn toggle_row(&mut self, i: usize, to: Option<bool>) {
        let page = self.page;
        let Some(r) = self.list().and_then(|l| l.rows.get(i)).copied() else { return };
        let Some(open) = r.expand else { return };
        if to == Some(open) {
            return;
        }
        let set = if page == Page::Users { &mut self.open_users } else { &mut self.model.open };
        if open {
            set.remove(&r.key);
        } else {
            set.insert(r.key);
        }
        self.rebuild();
        self.inv_rect(self.body());
    }
    pub fn mouse_up(&mut self, x: i32, y: i32) {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        let i = self.fly_at(x, y);
        if let Some(p) = &mut self.fly {
            if std::mem::take(&mut p.down) && p.r.has(x, y) {
                self.fly_pick(i);
            }
            return;
        }
        if self.drop.is_some() {
            if let Some(i) = self.drop_at(x, y) {
                self.drop_pick(Some(i));
            }
            return;
        }
        if let Some(d) = &mut self.dlg {
            let h = d.hit(x, y, self.s);
            let was = std::mem::take(&mut d.down);
            if h == was {
                match h {
                    Part::Primary if d.enabled() => return self.close_dialog(true),
                    Part::Close => return self.close_dialog(false),
                    Part::Link | Part::Copy => return self.dialog_part(h),
                    p => d.toggle(p),
                }
                d.layout(&mut self.tx, Rect::new(0, 0, self.w, self.h), self.s);
            }
            let r = d.rect;
            self.inv_rect(r);
            return;
        }
        match drag {
            Drag::Header(c, _) => {
                let Some(l) = self.list_mut() else { return };
                if l.drag_col.take().is_none() {
                    self.sort_by(c);
                }
                self.unring();
                self.save_cols();
                self.inv_rect(self.body());
            }
            Drag::ColEdge(..) => self.save_cols(),
            Drag::Row(double, arrow) => return self.row_up(x, y, double, arrow),
            _ => {}
        }
        let id = std::mem::replace(&mut self.down, Id::None);
        self.icons();
        if let Some(w) = self.wid.iter().find(|w| w.id == id) {
            self.inv_rect(w.r);
        }
        if id != Id::None && self.widget_at(x, y).is_some_and(|w| w.id == id && w.on) {
            self.click(id);
        }
    }
    /// A click on a column header. On Processes any column but the name breaks up
    /// the groups, and the name brings them back.
    fn sort_by(&mut self, c: u16) {
        if self.page == Page::Processes {
            self.flat = c != c::NAME;
        }
        let Some(l) = self.list_mut() else { return };
        l.click(c);
        l.scroll = 0;
        self.rebuild();
    }
    /// Whether Processes shows its three groups right now.
    fn grouped(&self) -> bool {
        self.st.group != 0 && !self.flat
    }
    pub fn cancel_drag(&mut self) {
        self.drag = Drag::None;
        self.down = Id::None;
        self.icons();
        if let Some(l) = self.list_mut() {
            l.drag_col = None;
        }
    }
    fn save_cols(&mut self) {
        if let Some((n, v)) = self.list().map(|l| (l.name, l.serialize())) {
            self.st.set_cols(n, v);
            self.dirty = true;
        }
    }
    fn click(&mut self, id: Id) {
        match id {
            Id::Burger => {
                self.st.nav_open ^= 1;
                self.dirty = true;
                self.layout();
                self.inv();
            }
            Id::Nav(p) => self.go(p),
            Id::Admin => self.cmd(Cmd::Admin),
            Id::SearchGo => {
                self.search.focus = true;
                self.inv();
            }
            Id::SearchClear | Id::ResetFilter => {
                self.search.clear();
                self.filter_changed();
            }
            Id::Cmd(c) => self.cmd(c),
            Id::More => self.more_menu(),
            Id::ClearHistory => self.cmd(Cmd::ClearHistory),
            Id::Card(i) | Id::Chev(i) => {
                let k = match i { 3 => 0, 4 => 1, _ => 2 };
                self.cards[k] = !self.cards[k];
                self.layout();
                if self.cards[k] {
                    let mut card = false;
                    let end = self.set_flow().into_iter().find(|(_, e)| {
                        card |= matches!(e, SE::Card { id, .. } if *id == i);
                        card && matches!(e, SE::End(_))
                    });
                    let up = self.d(50);
                    if let Some((r, _)) = end {
                        anim::start(K::Card(i), 367.0, r.inset(0, -up, 0, 0));
                    }
                }
                self.inv_rect(self.body());
            }
            Id::Combo(i) => self.combo(i),
            Id::Link => self.shell(None, "https://go.microsoft.com/fwlink/?linkid=2289845", ""),
            Id::SetCheck(i) => {
                *self.check_val(i) ^= 1;
                self.dirty = true;
                match i {
                    0 => crate::win::set_topmost(self.hwnd, self.st.on_top != 0),
                    4 => self.hist_rows(),
                    7 if self.st.dump_hv == 0 => self.st.dump_noness = 0,
                    _ => {}
                }
                self.layout();
                self.inv_rect(self.body());
            }
            _ => {}
        }
    }
    pub fn filter_changed(&mut self) {
        if let Some(l) = self.list_mut() {
            l.scroll = 0;
        }
        self.rebuild();
        self.layout();
        self.inv();
    }
    pub fn wheel(&mut self, x: i32, y: i32, delta: i32, horiz: bool) {
        let px = (delta as f32 / 120.0 * 84.0 * self.s) as i32;
        let s = self.s;
        if self.drop.is_some() || self.fly.is_some() {
            return;
        }
        if let Some(d) = &mut self.dlg {
            d.wheel(px);
            let r = d.rect;
            self.inv_rect(r);
            return;
        }
        match self.page {
            Page::Settings => {
                self.set_scroll = (self.set_scroll - px).min(self.set_h - self.body().h).max(0);
                self.layout();
            }
            Page::Performance => {
                if let Some(sn) = &self.snap {
                    self.perf.wheel(x, px, s, &sn.perf);
                }
            }
            _ => {
                if let Some(l) = self.list_mut() {
                    if horiz {
                        l.hscroll += px;
                    } else {
                        l.scroll -= px;
                    }
                    l.clamp();
                }
            }
        }
        self.hover_at(x, y, true);
        self.inv_rect(self.body());
    }

    /// Enter goes to the window of a row that has nothing to open, once it is let go.
    pub fn key_up(&mut self, vk: u16, shift: bool) {
        if vk == 0x0D && std::mem::take(&mut self.enter) && self.switchable() {
            self.cmd(if shift { Cmd::Front } else { Cmd::SwitchTo });
        }
    }
    /// Whether the selection is a single window of another program.
    fn switchable(&self) -> bool {
        self.target().is_some_and(|t| t.hwnd.is_some() && t.all.len() == 1 && t.who.pid != std::process::id())
    }
    pub fn char(&mut self, ch: char) {
        if let Some(d) = &mut self.dlg {
            if let Some(t) = d.inputs.iter_mut().find(|t| t.1.focus) {
                if !ch.is_control() {
                    t.1.insert(ch.encode_utf8(&mut [0; 4]));
                    let r = d.rect;
                    self.inv_rect(r);
                }
            }
            return;
        }
        if ch.is_control() {
            return;
        }
        if self.search.focus {
            self.search.insert(ch.encode_utf8(&mut [0; 4]));
            self.filter_changed();
        } else if self.list().is_some() {
            // Type-to-select on the first column.
            let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
            if now - self.typed.0 > 1000 {
                self.typed.1.clear();
            }
            self.typed.0 = now;
            self.typed.1.extend(ch.to_lowercase());
            let t = self.typed.1.clone();
            if let Some(i) = self.find_row(&t) {
                if let Some(l) = self.list_mut() {
                    l.select(i, false, false);
                    l.set_ring(true);
                }
                self.inv_rect(self.body());
                self.sync_commands();
            }
        }
    }
    fn row_name(&self, r: &Row) -> String {
        let s = self.snap.as_deref();
        match self.page {
            Page::Startup => self.start.get(r.idx as usize).map(|i| i.name.clone()).unwrap_or_default(),
            Page::AppHistory => self.hist.get(r.idx as usize).map(|i| i.name.clone()).unwrap_or_default(),
            Page::Processes => s.map(|s| self.model.cell(r, c::NAME, s, &self.st, &self.th).text.into_owned()).unwrap_or_default(),
            Page::Users => s.map(|s| user_cell(s, &self.model, r, c::NAME, &self.st, &self.th, None).text.into_owned()).unwrap_or_default(),
            Page::Details => s.and_then(|s| s.procs.get(r.idx as usize)).map(|p| p.st.image.clone()).unwrap_or_default(),
            Page::Services => s.and_then(|s| s.services.get(r.idx as usize)).map(|p| p.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }
    }
    fn find_row(&self, t: &str) -> Option<usize> {
        let l = self.list()?;
        let n = l.rows.len();
        let start = l.focus.and_then(|k| l.row_of(k)).map_or(0, |i| if t.chars().count() == 1 { i + 1 } else { i });
        (0..n).map(|k| (start + k) % n.max(1)).find(|&i| l.rows[i].kind != Kind::Group && self.row_name(&l.rows[i]).to_lowercase().starts_with(t))
    }
    /// Returns true when handled.
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        const TAB: u16 = 9;
        if let Some(p) = &self.fly {
            let n = p.items.len();
            let step = |by: usize| (1..=n).map(|k| (p.hot.min(if by == 1 { n - 1 } else { n }) + k * by) % n).find(|&i| p.on(i)).unwrap_or(usize::MAX);
            match vk {
                0x26 => self.fly_hot(step(n - 1)),
                0x28 => self.fly_hot(step(1)),
                13 | 32 => self.fly_pick(p.hot),
                27 | TAB => self.fly_close(),
                _ => {
                    // The letter behind the ampersand
                    let hit = |t: &str| t.split_once('&').and_then(|(_, r)| r.chars().next()).is_some_and(|c| c.to_ascii_uppercase() as u32 == vk as u32);
                    if let Some(i) = p.items.iter().position(|m| matches!(m, MI::Item(t, ..) | MI::Sub(t, ..) if hit(t))) {
                        self.fly_pick(i);
                    }
                }
            }
            return true;
        }
        if let Some(p) = &mut self.drop {
            match vk {
                0x26 => p.hot = p.hot.saturating_sub(1),
                0x28 => p.hot = (p.hot + 1).min(p.items.len() - 1),
                13 | 32 => {
                    let i = p.hot;
                    self.drop_pick(Some(i));
                    return true;
                }
                27 | TAB => {
                    self.drop_pick(None);
                    return true;
                }
                _ => return true,
            }
            let r = p.r;
            self.inv_rect(r);
            return true;
        }
        if let Some(d) = &mut self.dlg {
            let r = d.rect;
            if let Some(t) = d.inputs.iter_mut().find(|t| t.1.focus) {
                if !matches!(vk, 13 | 27 | TAB) {
                    let e = t.1.key(vk, ctrl, shift);
                    self.inv_rect(r);
                    return !matches!(e, Edit::No);
                }
            }
            match vk {
                13 => {
                    if matches!(d.focus, Part::Link | Part::Copy) {
                        let p = d.focus;
                        self.dialog_part(p);
                        return true;
                    }
                    let ok = d.focus != Part::Close && d.primary.is_some();
                    if (!ok || d.enabled()) && !(d.close.is_empty() && !ok) {
                        self.close_dialog(ok);
                    }
                }
                27 if !d.close.is_empty() => self.close_dialog(false),
                TAB => {
                    FOCUS.with(|f| f.set(true));
                    d.step(shift, self.s);
                }
                0x25 | 0x27 if matches!(d.focus, Part::List(_)) => {
                    if let Part::List(i) = d.focus {
                        if d.tree && d.list[i].shut != (vk == 0x25) {
                            d.toggle(Part::Arrow(i));
                            d.layout(&mut self.tx, Rect::new(0, 0, self.w, self.h), self.s);
                        }
                    }
                }
                32 => match d.focus {
                    Part::Primary | Part::Close => {
                        let ok = d.focus == Part::Primary;
                        self.close_dialog(ok);
                    }
                    Part::Link | Part::Copy => {
                        let p = d.focus;
                        self.dialog_part(p);
                    }
                    p => d.toggle(p),
                },
                _ => return false,
            }
            self.inv_rect(r);
            return true;
        }
        if alt {
            let c = match vk {
                0x45 => Cmd::EndTask,
                0x4E => Cmd::RunTask,
                0x56 if self.page == Page::Processes => Cmd::Eco,
                _ => return false,
            };
            self.cmd(c);
            return true;
        }
        if ctrl && vk == TAB {
            let i = PAGES.iter().position(|p| *p == self.page).unwrap_or(0) as i32;
            self.go(PAGES[(i + if shift { -1 } else { 1 }).rem_euclid(7) as usize]);
            return true;
        }
        if ctrl && (0x31..=0x37).contains(&vk) {
            self.go(PAGES[(vk - 0x31) as usize]);
            return true;
        }
        if ctrl && vk == 0x46 && self.searchable() {
            self.search.focus = true;
            self.search.all();
            self.inv();
            return true;
        }
        if vk == 0x74 {
            self.cmd(Cmd::Refresh);
            return true;
        }
        if self.search.focus {
            match vk {
                27 => {
                    if self.search.text.is_empty() {
                        self.blur();
                    } else {
                        self.search.clear();
                        self.filter_changed();
                    }
                    return true;
                }
                13 | TAB | 0x28 => {
                    self.blur();
                    if let Some(l) = self.list_mut() {
                        l.step(1, false, false);
                    }
                    self.sync_commands();
                    self.inv();
                    return true;
                }
                _ => {}
            }
            return match self.search.key(vk, ctrl, shift) {
                Edit::Changed => {
                    self.filter_changed();
                    true
                }
                Edit::Moved => {
                    self.inv_rect(self.search_rect());
                    true
                }
                Edit::No => false,
            };
        }
        if vk == 27 && self.perf.summary != 0 && self.page == Page::Performance {
            self.perf.summary = 0;
            self.layout();
            self.inv();
            return true;
        }
        if self.page == Page::Performance {
            match vk {
                0x26 | 0x28 => {
                    if let Some(s) = &self.snap {
                        self.perf.step(&s.perf, if vk == 0x28 { 1 } else { -1 });
                    }
                    self.inv_rect(self.body());
                }
                13 | 32 => {
                    self.perf.enter();
                    self.inv_rect(self.body());
                }
                0x43 if ctrl => self.cmd(Cmd::Copy),
                0x5D => self.context(None),
                _ => return false,
            }
            return true;
        }
        let multi = self.page == Page::Details;
        let page = self.page;
        self.enter = false;
        let Some(l) = self.list_mut() else { return false };
        let pg = l.page_rows();
        let cur = l.focus.and_then(|k| l.row_of(k));
        let head = l.head;
        match vk {
            // Tab goes between the column headers and the rows.
            TAB => match head {
                Some(_) => {
                    l.head = None;
                    if cur.is_none() {
                        l.step(1, false, false);
                    }
                }
                None => l.head_step(0),
            },
            0x25 | 0x27 if head.is_some() => l.head_step(if vk == 0x27 { 1 } else { -1 }),
            0x24 | 0x23 if head.is_some() => l.head_step(if vk == 0x23 { 999 } else { -999 }),
            0x0D | 0x20 if head.is_some() => self.sort_by(head.unwrap_or(0)),
            0x28 | 27 if head.is_some() => {
                l.head = None;
                if vk == 0x28 {
                    l.step(1, false, false);
                }
            }
            0x26 | 0x21 | 0x22 if head.is_some() => {}
            0x26 => l.step(-1, shift, multi),
            0x28 => l.step(1, shift, multi),
            0x21 => l.step(-pg, shift, multi),
            0x22 => l.step(pg, shift, multi),
            0x24 => l.step(i32::MIN / 2, shift, multi),
            0x23 => l.step(i32::MAX / 2, shift, multi),
            0x25 | 0x27 if !l.big => {}
            // Right opens a group, then goes through the cells of its row. Left goes back
            // through them, closes the group, and leaves a row inside one for the group.
            0x25 | 0x27 => {
                let Some(i) = cur else { return true };
                let (right, open, up) = (vk == 0x27, l.rows[i].expand, l.parent(i));
                if right && open == Some(false) {
                    self.toggle_row(i, Some(true));
                } else if !l.cell_step(right) && !right {
                    match up {
                        Some(p) => l.select(p, false, false),
                        None => self.toggle_row(i, Some(false)),
                    }
                }
            }
            0x0D | 0x20 if l.big => {
                if let Some(i) = cur {
                    if l.rows[i].expand.is_some() {
                        l.cell = None;
                        self.toggle_row(i, None);
                    } else if vk == 0x0D {
                        self.enter = true;
                    }
                }
            }
            0x41 if ctrl && multi => l.sel = l.rows.iter().map(|r| r.key).collect(),
            0x2E if page != Page::Startup => self.cmd(Cmd::EndTask),
            0x43 if ctrl => self.cmd(Cmd::CopyRow),
            0x5D => self.context(None),
            0x79 if shift => self.context(None),
            _ => return false,
        }
        FOCUS.with(|f| f.set(!matches!(vk, 27)));
        if let Some(l) = self.list_mut() {
            l.set_ring(vk != 27);
            if let Some(i) = l.focus.and_then(|k| l.row_of(k)).filter(|_| l.head.is_none()) {
                l.reveal(i);
            }
        }
        self.inv_rect(self.body());
        self.sync_commands();
        true
    }

    // ---- menus -----------------------------------------------------------------------------
    fn popup(&mut self, m: Vec<MI>, at: Option<(i32, i32)>) {
        let menu = Menu(m);
        if self.hwnd.is_invalid() {
            return println!("{}", menu.text());
        }
        self.modal.push(Box::new(move |h| {
            if let Some(c) = menu.show(h, at) {
                crate::win::with(|a| a.cmd(c));
            }
        }));
    }
    fn more_menu(&mut self) {
        let (btns, mut m) = self.buttons();
        let mut v: Vec<MI> = btns.iter().filter(|b| self.overflow.contains(&b.cmd)).map(|b| MI::item(b.label, b.cmd, b.on)).collect();
        if !v.is_empty() && !m.is_empty() {
            v.push(MI::Sep);
        }
        let Some(q) = self.wid.iter().find(|w| w.id == Id::More).map(|w| w.r) else { return };
        // A lone "View" menu opens directly.
        if v.is_empty() && m.len() == 1 && matches!(m[0], MI::Sub(..)) {
            if let MI::Sub(_, s, _) = m.remove(0) {
                return self.fly_open(s, true, q.x, q.b() + self.d(4));
            }
        }
        v.append(&mut m);
        self.fly_open(v, false, q.r() + self.d(6), q.b() + self.d(3));
    }
    /// Opens a flyout with its left (View) or right edge at x.
    fn fly_open(&mut self, items: Vec<MI>, view: bool, x: i32, y: i32) {
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for m in &items {
            if let MI::Item(t, ..) | MI::Sub(t, ..) = m {
                let (t, k) = t.split_once('\t').unwrap_or((t, ""));
                a = a.max(self.tx.width(&t.replace('&', ""), font::X14));
                b = b.max(if matches!(m, MI::Sub(..)) { 12.0 } else if k.is_empty() { 0.0 } else { self.tx.width(k, font::X12) });
            }
        }
        let extra = if b > 0.0 { b + 36.0 * self.s } else { 0.0 };
        let w = (a + extra).ceil() as i32 + self.d(if view { 60 } else { 52 });
        let glyphs = items.iter().map(|m| if let MI::Item(_, c, ..) | MI::Radio(_, c, ..) = m { self.fly_icon(*c) } else { "" }).collect();
        let mut p = Fly { items, view, hot: usize::MAX, down: false, r: Rect::new(0, 0, 0, 0), glyphs };
        let h = self.d(p.top(p.items.len()) + if view { 3 } else { 5 });
        let x = if view { x } else { x - w };
        p.r = Rect::new(x.min(self.w - w).max(0), y.min(self.h - h).max(0), w, h);
        self.drop = None;
        let g = self.d(18);
        anim::start(K::Fly, 250.0, p.r.inset(-g, -g, -g, -g));
        self.fly = Some(p);
        self.set_tip(String::new());
        self.inv();
    }
    fn fly_at(&self, x: i32, y: i32) -> usize {
        let Some(p) = self.fly.as_ref().filter(|p| p.r.has(x, y)) else { return usize::MAX };
        (0..p.items.len()).find(|&i| p.on(i) && (self.d(p.top(i))..self.d(p.top(i + 1))).contains(&(y - p.r.y))).unwrap_or(usize::MAX)
    }
    fn fly_hot(&mut self, i: usize) {
        if let Some(p) = self.fly.as_mut().filter(|p| p.hot != i) {
            p.hot = i;
            let r = p.r;
            self.inv_rect(r);
        }
    }
    pub fn fly_close(&mut self) {
        self.hide_bubble();
        if let Some(p) = self.fly.take() {
            self.inv();
            self.fly_gone(&p);
        }
    }
    fn fly_gone(&mut self, p: &Fly) {
        self.leave(p.r, if p.view { Leave::Fade(83.0) } else { Leave::Slide }, |cx| p.paint(cx, 1.0));
    }
    fn fly_pick(&mut self, i: usize) {
        if !self.fly.as_ref().is_some_and(|p| p.on(i)) {
            return;
        }
        let Some(mut p) = self.fly.take() else { return };
        self.inv();
        self.fly_gone(&p);
        let y = p.r.y + self.d(p.top(i));
        match p.items.swap_remove(i) {
            MI::Item(_, c, ..) => self.cmd(c),
            MI::Sub(_, s, _) => self.fly_open(s, true, p.r.x - self.d(120), y),
            _ => {}
        }
        self.layout();
    }
    fn combo(&mut self, i: u8) {
        let items: Vec<(&'static str, Cmd)> = match i {
            0 => ["Use system setting", "Light", "Dark"].iter().enumerate().map(|(k, t)| (*t, Cmd::Theme(k as u8))).collect(),
            1 => PAGES.iter().enumerate().map(|(k, p)| (p.title(), Cmd::StartPage(k as u8))).collect(),
            _ => ["High", "Normal", "Low", "Paused"].iter().enumerate().map(|(k, t)| (*t, Cmd::Speed(k as u8))).collect(),
        };
        let sel = [self.st.theme, self.st.start_page, self.st.speed][i.min(2) as usize].min(items.len() as u32 - 1) as usize;
        let Some(q) = self.wid.iter().find(|w| w.id == Id::Combo(i)).map(|w| w.r) else { return };
        let w = items.iter().map(|t| self.tx.width(t.0, font::X14).ceil() as i32).max().unwrap_or(0);
        // The list covers its box, with the chosen item in the box's place.
        let w = (w + self.d(36)).max(q.w);
        let h = self.d(37 * items.len() as i32 + 10);
        let x = q.x.min(self.w - w).max(0);
        let y = (q.y - self.d(7 + 37 * sel as i32)).min(self.h - h).max(0);
        let r = Rect::new(x, y, w, h);
        let p = Drop { items, sel, hot: sel, r };
        anim::start(K::Drop, anim::DROP + anim::DROP_SHADOW, p.area(self.s));
        self.inv_rect(p.area(self.s));
        self.drop = Some(p);
        self.set_tip(String::new());
    }
    /// Which entry of the open list is at this point.
    fn drop_at(&self, x: i32, y: i32) -> Option<usize> {
        let p = self.drop.as_ref().filter(|p| p.r.has(x, y))?;
        let i = (y - p.r.y - self.d(5)) / self.d(37);
        (i >= 0 && (i as usize) < p.items.len()).then_some(i as usize)
    }
    fn drop_pick(&mut self, i: Option<usize>) {
        let Some(p) = self.drop.take() else { return };
        // It goes at once, as in every WinUI 3 app.
        anim::stop(K::Drop);
        self.inv_rect(p.area(self.s));
        if let Some(i) = i.filter(|i| *i != p.sel) {
            self.cmd(p.items[i].1);
        }
        self.layout();
    }
    fn engine_menu(&mut self, k: usize) {
        let (Some(s), Res::Gpu(l)) = (&self.snap, self.perf.sel) else { return };
        let Some(g) = s.perf.gpus.iter().find(|g| g.luid == l) else { return };
        let v = g.engines.iter().enumerate().map(|(i, e)| MI::item(&e.name, Cmd::EngineSel(k as u8, i as u8), true)).collect();
        let at = self.perf.zones.iter().find(|z| z.1 == PHit::Engine(k)).map(|z| (z.0.x, z.0.b()));
        self.popup(v, at);
    }
    pub fn context(&mut self, at: Option<(i32, i32)>) {
        if self.dlg.is_some() {
            return;
        }
        if self.fly.is_some() || self.drop.is_some() {
            self.fly_close();
            return self.drop_pick(None);
        }
        let (x, y) = at.unwrap_or(self.mouse);
        if self.page == Page::Performance {
            return self.perf_menu();
        }
        let mut hdr = None;
        let Some(l) = self.list() else { return };
        let stuck = match l.hit(x, y) {
            Hit::Row(i, _) if l.rows[i].kind == Kind::Group && at.is_some() => return,
            Hit::Row(i, _) => self.stuck(i),
            _ => false,
        };
        let Some(l) = self.list_mut() else { return };
        let mut pos = None;
        if at.is_some() {
            match l.hit(x, y) {
                Hit::Header(c) | Hit::Edge(c) => hdr = Some(c),
                Hit::Row(i, _) | Hit::Expander(i) => {
                    l.press(i, true, stuck);
                    l.set_ring(true);
                }
                _ => return,
            }
        } else if let Some(i) = l.focus.and_then(|k| l.row_of(k)) {
            let r = l.row_rect(i);
            pos = Some((r.x + 40, r.b()));
        }
        self.inv_rect(self.body());
        self.sync_commands();
        let m = if let Some(c) = hdr { self.header_menu(c) } else { self.row_menu() };
        if !m.is_empty() {
            self.popup(m, pos);
        }
    }
    fn units(&self, disk: &str) -> Vec<MI> {
        let s = &self.st;
        let two = |p: u32, f: fn(bool) -> Cmd| vec![MI::radio("Percents", f(true), p != 0), MI::radio("Values", f(false), p == 0)];
        vec![MI::sub("&Memory", two(s.mem_pct, Cmd::MemPct)), MI::sub(disk, two(s.disk_pct, Cmd::DiskPct)), MI::sub("&Network", two(s.net_pct, Cmd::NetPct))]
    }
    fn header_menu(&self, c: u16) -> Vec<MI> {
        let Some(l) = self.list() else { return vec![] };
        match self.page {
            Page::Details => return vec![MI::item("Hi&de column", Cmd::HideCol(c), c != 1), MI::item("&Select columns", Cmd::Columns, true)],
            Page::Services => return vec![],
            _ => {}
        }
        // The name column cannot be hidden and is not listed.
        let mut v: Vec<MI> = l.defs[1..].iter().map(|d| MI::check(&d.title.replace('&', "&&"), Cmd::ColToggle(d.id), l.cols.iter().any(|c| c.id == d.id && c.on))).collect();
        if matches!(self.page, Page::Processes | Page::Users) {
            v.extend([MI::Sep, MI::sub("Resource &values", self.units("D&isk"))]);
        }
        v
    }
    fn live_dump_menu(&self) -> MI {
        MI::sub(
            "Create &live kernel memory dump file",
            vec![MI::item("&Full live kernel memory dump", Cmd::KDumpFull, true), MI::item("&Kernel stacks memory dump", Cmd::KDumpStacks, true), MI::Sep, MI::item("Change memory dump &settings", Cmd::DumpSettings, true)],
        )
        .enable(actions::live_dumps())
    }
    /// Rows of the Processes and Users pages. `whole`: the row stands for a group of processes, not for one.
    fn proc_menu(&self, p: &Proc, wins: usize, whole: bool, mut v: Vec<MI>) -> Vec<MI> {
        let explorer = p.st.image.eq_ignore_ascii_case("explorer.exe");
        // System and its like cannot be touched.
        let sys = p.pseudo() || p.pid == 4 || p.st.image == "Secure System";
        let one = !whole && !sys;
        if p.pid != std::process::id() {
            let uwp = !whole && actions::immersive(p.pid);
            let users = self.page == Page::Users;
            if whole || if uwp && !explorer { wins == 1 } else { users && wins > 0 } {
                v.push(MI::item("Switch &to", Cmd::SwitchTo, !whole));
            }
        }
        v.extend([
            if explorer { MI::item("&Restart", Cmd::Restart, true) } else { MI::item("&End task", Cmd::EndTask, !sys) },
            MI::sub("Resource &values", self.units("Dis&k")),
            MI::item("Provide feed&back", Cmd::Feedback, actions::has_feedback()),
            MI::Sep,
            MI::check("Efficiency &mode", Cmd::Eco, p.eco).enable(one && !eco_denied(p)),
        ]);
        if p.pid != 4 {
            if actions::has_debugger() {
                v.push(MI::item("&Debug", Cmd::Debug, one));
            }
            v.push(MI::item("&Create memory dump file", Cmd::Dump, one));
        } else if self.page == Page::Processes {
            v.push(self.live_dump_menu());
        }
        let file = !whole && !p.pseudo();
        v.extend([
            MI::Sep,
            MI::item("&Go to details", Cmd::GoDetails, !whole),
            MI::item("&Open file location", Cmd::OpenLoc, file),
            MI::item("&Search online", Cmd::Search, true),
            MI::item("Propert&ies", Cmd::Props, file),
        ]);
        v
    }
    fn row_menu(&self) -> Vec<MI> {
        let (Some(row), Some(s)) = (self.sel_row(), &self.snap) else { return vec![] };
        let fold = match row.expand {
            Some(false) => vec![MI::item("Ex&pand", Cmd::Expand, true)],
            Some(true) => vec![MI::item("Colla&pse", Cmd::Collapse, true)],
            None => vec![],
        };
        let sub = (row.sub & 0x3fff_ffff) as usize;
        match self.page {
            Page::Processes if row.kind == Kind::Group => vec![],
            Page::Processes => {
                let Some(g) = self.model.groups.get(row.idx as usize) else { return vec![] };
                match row.sub >> 30 {
                    0 => s.procs.get(g.main).map_or(vec![], |p| self.proc_menu(p, g.wins.len(), g.procs.len() > 1, fold)),
                    1 => s.procs.get(sub).map_or(vec![], |p| self.proc_menu(p, g.wins.iter().filter(|w| w.pid == p.pid).count(), false, fold)),
                    2 => {
                        let mine = g.wins.get(sub).is_some_and(|w| w.pid == std::process::id());
                        let mut v = vec![MI::item("Switch &to", Cmd::SwitchTo, true), MI::item("&Bring to front", Cmd::Front, true), MI::item("&Minimize", Cmd::MinWin, true), MI::item("Ma&ximize", Cmd::MaxWin, true)];
                        if mine {
                            v.clear();
                        }
                        v.push(MI::item("&End task", Cmd::EndTask, true));
                        v
                    }
                    _ => vec![MI::item("&Stop", Cmd::StopChild, true), MI::item("Open Ser&vices", Cmd::OpenServices, true), MI::item("Search &online", Cmd::Search, true)],
                }
            }
            Page::Details => {
                let Some(p) = s.procs.get(row.idx as usize) else { return vec![] };
                let ok = !p.pseudo() && p.pid != 4 && p.pid != 1;
                let one = self.list().is_some_and(|l| l.sel.len() == 1);
                let cur = if ok { actions::priority(p.pid) } else { 0 };
                let pr = [("&Realtime", 0x100), ("&High", 0x80), ("&Above normal", 0x8000), ("&Normal", 0x20), ("&Below normal", 0x4000), ("&Low", 0x40)].iter().map(|(n, c)| MI::radio(n, Cmd::Prio(*c), cur == *c).enable(ok)).collect();
                let virt = p.st.det.get().and_then(|d| d.virt).filter(|_| ok);
                let mut v = vec![MI::item("&End task", Cmd::EndTask, ok), MI::item("End process &tree", Cmd::EndTree, ok)];
                if p.st.image.eq_ignore_ascii_case("explorer.exe") {
                    v.push(MI::item("&Restart", Cmd::Restart, true));
                }
                v.extend([
                    MI::item("Provide feed&back", Cmd::Feedback, actions::has_feedback()),
                    MI::Sep,
                    MI::check("Efficiency &mode", Cmd::Eco, p.eco).enable(ok && !eco_denied(p)),
                    MI::sub("Set &priority", pr),
                    MI::item("Set a&ffinity", Cmd::Affinity, ok && one),
                    MI::Sep,
                    MI::item("&Analyze wait chain", Cmd::WaitChain, ok && one && !p.suspended),
                ]);
                if actions::has_debugger() {
                    v.push(MI::item("&Debug", Cmd::Debug, ok));
                }
                v.push(MI::check("UAC &virtualization", Cmd::Virt, virt == Some(Virt::Enabled)).enable(matches!(virt, Some(Virt::Enabled | Virt::Disabled))));
                v.push(if p.pid == 4 { self.live_dump_menu() } else { MI::item("&Create memory dump file", Cmd::Dump, ok) });
                v.extend([
                    MI::Sep,
                    MI::item("&Open file location", Cmd::OpenLoc, ok || p.pid == 4),
                    MI::item("Search o&nline", Cmd::Search, one),
                    MI::item("P&roperties", Cmd::Props, ok || p.pid == 4),
                    MI::item("Go to &service(s)", Cmd::GoServices, ok),
                ]);
                v
            }
            Page::Startup => {
                let Some(i) = self.sel_start() else { return vec![] };
                // Entries for all users need an administrator.
                let can = self.elevated || !matches!(i.src, startup::Source::Approved(true, ..));
                vec![
                    if i.enabled { MI::item("&Disable", Cmd::Disable, can) } else { MI::item("&Enable", Cmd::Enable, can) },
                    MI::Sep,
                    MI::item("&Open file location", Cmd::OpenLoc, true),
                    MI::item("&Search online", Cmd::Search, true),
                    MI::item("Propert&ies", Cmd::Props, true),
                ]
            }
            Page::Users => {
                let Some(u) = self.sel_user() else {
                    return s.procs.get(sub).map(|p| self.proc_menu(p, s.wins.iter().filter(|w| w.pid == p.pid).count(), false, fold)).unwrap_or_default();
                };
                let me = u.id == users::current();
                let all = !me && self.elevated;
                let mut v = fold;
                let mut add = |show: bool, l: &str, c: Cmd| {
                    if show {
                        v.push(MI::item(l, c, true));
                    }
                };
                add(!me, "&Connect", Cmd::Connect);
                add(me || all && u.active, "&Disconnect", Cmd::Disconnect);
                add(all, "S&ign off", Cmd::SignOut);
                add(all, "&Send message", Cmd::Message);
                add(!me && !u.active && unsafe { GetSystemMetrics(SM_REMOTESESSION) } == 0, "S&witch user account", Cmd::SwitchUser);
                v.extend([MI::Sep, MI::item("&Manage user accounts", Cmd::ManageUsers, true)]);
                v
            }
            Page::Services => {
                let Some(x) = self.sel_svc() else { return vec![] };
                // Starting and continuing count as running; every way of not running can be started.
                let up = matches!(x.state, 2 | 4 | 5);
                vec![
                    MI::item("&Start", Cmd::SvcStart, !up),
                    MI::item("S&top", Cmd::SvcStop, up),
                    MI::item("&Restart", Cmd::SvcRestart, up),
                    MI::Sep,
                    MI::item("Open Ser&vices", Cmd::OpenServices, true),
                    MI::item("Search &online", Cmd::Search, true),
                    MI::item("Go to &details", Cmd::GoDetails, up),
                ]
            }
            Page::AppHistory => match self.sel_hist() {
                Some(h) if !h.launch().is_empty() => vec![MI::item("Switch &to", Cmd::OpenApp, true), MI::item("&Search online", Cmd::Search, true), MI::item("&Properties", Cmd::Props, true)],
                _ => vec![],
            },
            _ => vec![],
        }
    }
    fn perf_menu(&mut self) {
        let Some(s) = &self.snap else { return };
        let (sel, st, p) = (self.perf.sel, &self.st, &s.perf);
        let (mx, my) = self.mouse;
        let copy = [MI::Sep, MI::item("&Copy \tCtrl+C", Cmd::Copy, true)];
        if matches!(self.perf.hit(mx, my), PHit::Side(_) | PHit::SideBg) {
            let mut v = vec![MI::check("Summary vie&w", Cmd::Summary, self.perf.summary == 2), MI::item(if st.side_graphs == 0 { "&Show graphs" } else { "&Hide graphs" }, Cmd::SideGraphs, true)];
            v.extend(copy);
            return self.popup(v, None);
        }
        let mut v = Vec::new();
        match sel {
            Res::Cpu => {
                let g = |i: u8, t: &str| MI::radio(t, Cmd::CpuGraph(i), st.cpu_graph == i as u32);
                v.push(MI::sub("C&hange graph to", vec![g(0, "&Overall utilization"), g(1, "&Logical processors").enable(p.cpu.per.len() > 1), g(2, "&NUMA nodes").enable(p.cpu.nodes.len() > 1)]));
                if self.perf.zones.iter().any(|z| z.1 == PHit::Chart && z.0.has(mx, my)) {
                    v.push(MI::check("Show &kernel times", Cmd::Kernel, st.kernel != 0));
                }
            }
            Res::Gpu(_) => v.push(MI::sub("C&hange graph to", vec![MI::radio("&Single engine", Cmd::GpuSingle(true), st.gpu_single != 0), MI::radio("Multiple &engines", Cmd::GpuSingle(false), st.gpu_single == 0)])),
            _ => {}
        }
        v.extend([MI::Sep, MI::check("Graph summary vie&w", Cmd::Summary, self.perf.summary == 1)]);
        let npu = |l| p.gpus.iter().any(|g| g.luid == l && g.npu);
        // One entry per kind, which leads to the first of them.
        let one = |t: &str, r: Option<Res>, on: bool| MI::radio(t, r.map_or(Cmd::None, Cmd::View), on).enable(r.is_some());
        let mut w = vec![
            one("C&PU", Some(Res::Cpu), sel == Res::Cpu),
            one("&Memory", Some(Res::Mem), sel == Res::Mem),
            one("&Disk", p.disks.first().map(|d| Res::Disk(d.index)), matches!(sel, Res::Disk(_))),
            one("&Network", p.nets.first().map(|n| Res::Net(n.luid)), matches!(sel, Res::Net(_))),
            one("&GPU", p.gpus.iter().find(|g| !g.npu).map(|g| Res::Gpu(g.luid)), matches!(sel, Res::Gpu(l) if !npu(l))),
        ];
        if let Some(g) = p.gpus.iter().find(|g| g.npu) {
            w.push(one("NP&U", Some(Res::Gpu(g.luid)), matches!(sel, Res::Gpu(l) if npu(l))));
        }
        v.push(MI::sub("&View", w));
        if matches!(sel, Res::Net(_)) {
            v.push(MI::item("View network &details", Cmd::NetDetails, true));
        }
        v.extend(copy);
        self.popup(v, None);
    }

    // ---- dialogs ------------------------------------------------------------------------------
    pub fn show_dialog(&mut self, mut d: Dialog) {
        self.blur();
        self.cancel_drag();
        if let Some(i) = d.inputs.first_mut() {
            i.1.focus = true;
        }
        d.layout(&mut self.tx, Rect::new(0, 0, self.w, self.h), self.s);
        let g = self.d(48);
        anim::forget();
        anim::start(K::Smoke, 83.0, Rect::new(0, 0, self.w, self.h));
        anim::start(K::Dialog, 250.0, d.rect.inset(-g, -g, -g, -g));
        self.dlg = Some(d);
        self.inv();
    }
    pub fn close_dialog(&mut self, ok: bool) {
        if let Some(mut d) = self.dlg.take() {
            self.inv();
            self.leave(d.rect, Leave::Dialog, |cx| d.paint(cx));
            anim::forget();
            self.set_tip(String::new());
            if let Some(f) = if ok { d.done.take() } else { d.cancel.take() } {
                f(self, &d);
            }
        }
    }
    fn dialog_part(&mut self, p: Part) {
        let Some(d) = &self.dlg else { return };
        if let (Part::Link, Some((_, u))) = (p, d.hint) {
            self.shell(None, u, "");
        } else if let (Part::Copy, Some(t)) = (p, &d.copy) {
            set_clipboard(t);
        }
    }
    /// `_what` names the failed action; the window itself does not say it.
    pub fn error(&mut self, _what: &str, code: u32) {
        let (t, m) = match code {
            5 if !self.elevated => ("Access denied.", "You need administrator privileges to complete this task. Select 'Run as administrator' from the Navigation pane and try again.".into()),
            87 => ("The operation could not be completed.", "The operation is not valid for this process.".into()),
            c => ("The operation could not be completed.", win_err(c)),
        };
        self.show_dialog(Dialog::error(t, &m));
    }
    /// Whether `who`, or with `tree` anything they started, takes Windows down with it.
    fn critical(&self, who: &[Who], tree: bool) -> Option<Who> {
        let find = |v: &[Who]| v.iter().copied().find(|w| actions::critical(w.pid));
        find(who).or_else(|| self.snap.as_ref().filter(|_| tree).and_then(|s| find(&actions::family(&s.procs, who))))
    }
    /// Asks before Windows itself goes down; `name` is what `who` is called on screen.
    fn warned(&mut self, who: &[Who], tree: bool, name: Option<&str>) -> bool {
        let Some(c) = self.critical(who, tree) else { return false };
        let image = || self.snap.as_ref().and_then(|s| s.procs.iter().find(|p| p.pid == c.pid)).map_or(format!("PID {}", c.pid), |p| p.st.image.clone());
        let name = name.filter(|_| who.contains(&c)).map_or_else(image, str::to_string);
        let who = who.to_vec();
        self.show_dialog(Dialog::new(
            &format!("Do you want to end the system process '{name}'?"),
            "Ending this process will cause Windows to become unusable or shut down, causing you to lose any data hasn't been saved. Are you sure you want to continue?",
            "Shut down",
            "Cancel",
            move |a, _| a.end_now(who, tree),
        ));
        true
    }
    /// Unlike `end_now`, looks once more for processes Windows cannot do without:
    /// others may have been started since the question was asked.
    fn end(&mut self, who: Vec<Who>, tree: bool) {
        if !self.warned(&who, tree, None) {
            self.end_now(who, tree);
        }
    }
    fn end_now(&mut self, who: Vec<Who>, tree: bool) {
        let all = match &self.snap {
            Some(s) if tree => actions::family(&s.procs, &who),
            _ => who,
        };
        let mut err = None;
        for p in &all {
            match actions::kill(*p) {
                // 87: it exited on its own while we were working through the list.
                Ok(()) | Err(87) => {}
                Err(e) => err = Some(e),
            }
        }
        self.eng.refresh();
        if let Some(e) = err {
            self.error(if tree { "Unable to terminate process tree" } else { "Unable to terminate process" }, e);
        }
    }
    fn end_task(&mut self, tree: bool) {
        let Some(t) = self.target() else { return };
        if t.win_only {
            if let Some(h) = t.hwnd {
                unsafe {
                    let _ = PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }
        if self.warned(&t.all, tree, Some(&t.name)) {
            return;
        }
        if self.page != Page::Details {
            return self.end_now(t.all, tree);
        }
        let many = t.all.len() > 1;
        let (a, b, c) = match (many, tree) {
            (false, false) => (format!("Do you want to end {}?", t.name), "If an open program is associated with this process, it will close and you will lose any unsaved data. If you end a system process, it might result in system instability. Are you sure you want to continue?", "End process"),
            (false, true) => (format!("Do you want to end the process tree of {}?", t.name), "If open programs or processes are associated with this process tree, they will close and you will lose any unsaved data. If you end a system process, it might result in system instability. Are you sure you want to continue?", "End process tree"),
            (true, false) => ("Do you want to end the selected processes?".into(), "If open programs are associated with the selected processes, they will close and you will lose any unsaved data. If you end a system process, it might result in system instability. Are you sure you want to continue?", "End process"),
            (true, true) => ("Do you want to end the selected process trees?".into(), "If open programs or processes are associated with the selected process trees, they will close and you will lose any unsaved data. If you end a system process, it might result in system instability. Are you sure you want to continue?", "End process tree"),
        };
        self.show_dialog(Dialog::new(&a, b, c, "Cancel", move |x, _| x.end(t.all, tree)));
    }
    fn set_eco(&mut self, t: Target) {
        let mut err = None;
        for p in &t.all {
            if let Err(e) = actions::set_eco(*p, !t.eco) {
                err = Some(e);
            }
        }
        self.eng.refresh();
        if let Some(e) = err {
            self.error("Unable to turn on Efficiency mode", e);
        }
    }
    fn eco(&mut self) {
        let Some(t) = self.target().filter(|t| !t.win_only && !t.no_eco) else { return };
        if t.eco || self.st.ask_eco == 0 {
            return self.set_eco(t);
        }
        let mut d = Dialog::new(
            &format!("Do you want to turn on Efficiency mode for '{}'?", t.name),
            "Efficiency mode will lower process priority and improve power efficiency but may cause instability for certain processes. Do you want to continue?",
            "OK",
            "Cancel",
            move |a, d| {
                if d.check.as_ref().is_some_and(|c| c.1) {
                    a.st.ask_eco = 0;
                    a.dirty = true;
                }
                a.set_eco(t);
            },
        );
        d.check = Some(("Don't ask me again".into(), false));
        self.show_dialog(d);
    }
    fn affinity(&mut self) {
        let Some(t) = self.target() else { return };
        match actions::affinity(t.who.pid) {
            Err(e) => self.error("Unable to access or set process affinity", e),
            Ok((g, m, sys)) => {
                let mut list = vec![Check { label: "All Processors".into(), on: m == sys, ..Default::default() }];
                for i in 0..64 {
                    if sys >> i & 1 == 1 {
                        list.push(Check { label: if g > 0 { format!("CPU {i} (Group {g})") } else { format!("CPU {i}") }, on: m >> i & 1 == 1, id: 1 << i, ..Default::default() });
                    }
                }
                let who = t.who;
                let mut d = Dialog::new("Processor affinity", &format!("Which processors are allowed to run \"{}\"?", t.image), "OK", "Cancel", move |a, d| {
                    let m = d.list.iter().filter(|c| c.on).fold(0, |m, c| m | c.id as usize);
                    if let Err(e) = actions::set_affinity(who, m) {
                        a.error("Unable to access or set process affinity", e);
                    }
                });
                d.list = list;
                d.all = true;
                d.need_list = true;
                self.show_dialog(d);
            }
        }
    }
    fn columns(&mut self) {
        let Some(l) = self.list() else { return };
        let list = l.defs.iter().filter(|d| d.id != l.defs[0].id).map(|d| Check { label: d.title.into(), on: l.cols.iter().any(|c| c.id == d.id && c.on), id: d.id as u64, ..Default::default() }).collect();
        let mut d = Dialog::new("Select columns", "Select the columns that will appear on the table.", "OK", "Cancel", |a, d| {
            if let Some(l) = a.list_mut() {
                for k in &d.list {
                    if let Some(c) = l.cols.iter_mut().find(|c| c.id as u64 == k.id) {
                        c.on = k.on;
                    }
                }
                l.clamp();
            }
            a.save_cols();
            a.inv();
        });
        d.list = list;
        self.show_dialog(d);
    }
    fn wait_chain(&mut self) {
        let Some(t) = self.target() else { return };
        let name = t.image.clone();
        let pid = t.who.pid;
        self.eng.job(move || actions::wait_chain(pid), move |a, v| {
            let nm = |p: u32| a.snap.as_ref().and_then(|s| s.procs.iter().find(|x| x.pid == p)).map_or(format!("PID {p}"), |x| x.st.image.clone());
            let hung = a.snap.as_ref().is_some_and(|s| s.wins.iter().any(|w| w.pid == pid && w.hung));
            let susp = a.snap.as_ref().is_some_and(|s| s.procs.iter().any(|p| p.pid == pid && p.suspended));
            let mut list: Vec<Check> = Vec::new();
            let others: Vec<u32> = v.iter().flat_map(|n| n.chain.iter().map(|c| c.0)).filter(|p| *p != pid).collect();
            for n in v.iter().filter(|n| !n.chain.is_empty()) {
                list.push(Check { label: format!("{} (PID: {}) Thread: {}", nm(n.pid), n.pid, n.tid), id: n.pid as u64, ..Default::default() });
                for (k, c) in n.chain.iter().enumerate() {
                    list.push(Check { label: format!("{} (PID: {}) Thread: {}", nm(c.0), c.0, c.1), id: c.0 as u64, indent: k as i32 + 1, ..Default::default() });
                }
            }
            let msg = if v.iter().any(|n| n.cycle) {
                format!("{name} is in deadlock. You can end the process to resolve the deadlock immediately, or you can wait to see if the issue resolves itself.")
            } else if let Some(o) = others.first() {
                format!("{name} is waiting for another process ({}).", nm(*o))
            } else if v.iter().any(|n| n.network) {
                format!("One or more threads of {name} are waiting to finish network I/O.")
            } else if !list.is_empty() {
                format!("One or more threads of {name} are in waiting status.")
            } else if susp {
                format!("{name} is suspended.")
            } else if hung {
                format!("{name} is not responding.")
            } else {
                format!("{name} is running normally.")
            };
            // As they are now; one started later under the same number is not meant.
            let shown: Vec<Who> = a.snap.iter().flat_map(|s| s.procs.iter()).filter(|p| list.iter().any(|c| c.id == p.pid as u64)).map(Who::of).collect();
            let mut d = Dialog::new("Analyze wait chain", &msg, "End process", "Cancel", move |a, d| {
                let who = shown.into_iter().filter(|w| d.list.iter().any(|c| c.on && c.id == w.pid as u64)).collect();
                a.end(who, false);
            });
            d.hint = Some((
                "The analyze wait chain tree shows which processes (root nodes in the tree) are using, or waiting to use, a resource that is being used by another process (child nodes in the tree) and is required for the selected process to continue.",
                "https://go.microsoft.com/fwlink/?LinkID=136333",
            ));
            d.list = list;
            d.tree = true;
            d.need_list = true;
            a.show_dialog(d);
        });
    }
    /// Asks a running dump to stop; its result then replaces the dialog.
    fn dump_wait(&mut self, title: &str, body: &str) {
        actions::cancel_dump(false);
        let mut d = Dialog::info(title, body, "Cancel");
        d.busy = true;
        d.cancel = Some(Box::new(|_, _| actions::cancel_dump(true)));
        self.show_dialog(d);
    }
    fn dump_done(&mut self, title: &'static str, p: String) {
        let q = p.clone();
        let mut d = Dialog::new(title, &format!("The file has been successfully created.\n\nThe file is located at \"{p}\""), "Open file location", "OK", move |a, _| a.open_loc(q));
        d.copy = Some(p);
        self.show_dialog(d);
    }
    fn dump(&mut self) {
        let Some(t) = self.target() else { return };
        const T: &str = "Collecting process memory dump";
        self.dump_wait(T, "Please wait while the process is written to the file.");
        let (who, img) = (t.who, t.image);
        self.eng.job(move || actions::dump(who, &img), |a, r| {
            a.dlg = None;
            match r {
                Ok(p) => a.dump_done(T, p),
                Err(1223) => a.inv(),
                Err(e) => a.error("Dump process", e),
            }
        });
    }
    fn kernel_dump(&mut self, stacks: bool) {
        let s = &self.st;
        let o = actions::KDump { stacks_only: stacks, abort_on_pressure: s.dump_abort != 0, hypervisor: s.dump_hv != 0, nonessential: s.dump_noness != 0, user: s.dump_user != 0 };
        const T: &str = "Collecting kernel memory dump";
        self.dump_wait(T, "Please wait while the live kernel dump is written to the file.");
        self.eng.job(move || actions::kernel_dump(o), move |a, r| {
            a.dlg = None;
            match r {
                Ok(p) => a.dump_done(T, p),
                Err((actions::Fail::Cancelled, _)) => a.show_dialog(Dialog::info(T, "The live memory dump was cancelled.", "OK")),
                Err((actions::Fail::Denied, e)) => a.show_dialog(Dialog::info(T, &format!("The live memory dump could not be performed.\n\n{e}"), "OK")),
                Err((actions::Fail::Other, e)) => a.show_dialog(Dialog::new(T, &format!("The live memory dump was unsuccessful.\n\n{e}"), "Retry", "OK", move |a, _| a.kernel_dump(stacks))),
            }
        });
    }
    fn open_loc(&mut self, p: String) {
        self.eng.job(move || actions::open_location(&p), |a, r| {
            if let Err(e) = r {
                a.error("Open file location", e);
            }
        });
    }
    fn shell(&mut self, verb: Option<&'static str>, f: &str, args: &str) {
        let (f, args) = (f.to_string(), args.to_string());
        self.modal.push(Box::new(move |_| {
            if let Err(e) = actions::shell(verb, &f, &args) {
                if e != 1223 {
                    crate::win::with(|a| a.error("Task Manager", e));
                }
            }
        }));
    }
    fn toggle_startup(&mut self, on: bool) {
        let Some(i) = self.sel_start().cloned() else { return };
        match startup::set_enabled(&i, on) {
            Ok(()) => {
                self.load_startup();
            }
            Err(e) => self.error("Startup apps", e),
        }
    }
    fn svc(&mut self, c: Ctl) {
        if let Some(n) = self.sel_svc().map(|x| x.name.clone()) {
            self.ctl(n, c);
        }
    }
    fn ctl(&mut self, n: String, c: Ctl) {
        self.eng.job(move || services::control(&n, c), move |a, r| {
            a.eng.refresh();
            if let Err(e) = r {
                a.error(match c { Ctl::Start => "Unable to start service", Ctl::Stop => "Unable to stop service", Ctl::Restart => "Unable to restart service" }, e);
            }
        });
    }
    fn select_pid(&mut self, page: Page, pid: u32) {
        self.search.clear();
        self.go(page);
        self.rebuild();
        let find = |a: &App| -> Option<usize> {
            let (s, l) = (a.snap.as_ref()?, a.list()?);
            l.rows.iter().position(|r| if page == Page::Details { s.procs[r.idx as usize].pid == pid } else { s.services[r.idx as usize].pid == pid })
        };
        if let Some(i) = find(self) {
            if let Some(l) = self.list_mut() {
                l.select(i, false, false);
            }
        }
        if page == Page::Services {
            let keys: Vec<u64> = self.snap.iter().flat_map(|s| s.services.iter()).filter(|x| x.pid == pid).map(|x| hash(&x.name)).collect();
            if let Some(l) = self.list_mut() {
                l.sel = keys;
            }
        }
        self.layout();
        self.inv();
    }

    pub fn cmd(&mut self, c: Cmd) {
        match c {
            Cmd::None => {}
            Cmd::RunTask => self.modal.push(Box::new(|h| actions::run_dialog(h, HICON::default()))),
            Cmd::EndTask => self.end_task(false),
            Cmd::EndTree => self.end_task(true),
            Cmd::Restart => {
                let Some(t) = self.target() else { return };
                self.eng.job(
                    move || {
                        for p in &t.all {
                            let _ = actions::kill(*p);
                        }
                        // Winlogon normally brings the shell back; start it if it does not.
                        std::thread::sleep(std::time::Duration::from_millis(1500));
                        let up = unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), None).is_ok() };
                        if !up {
                            let _ = actions::spawn("explorer.exe");
                        }
                    },
                    |a, _| a.eng.refresh(),
                );
            }
            Cmd::Eco => self.eco(),
            Cmd::SwitchTo | Cmd::Front | Cmd::MinWin | Cmd::MaxWin => {
                let Some(h) = self.target().and_then(|t| t.hwnd) else { return };
                unsafe {
                    let h = HWND(h as _);
                    if c == Cmd::MinWin {
                        let _ = ShowWindowAsync(h, SW_MINIMIZE);
                        return;
                    }
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindowAsync(h, SW_RESTORE);
                    }
                    if c == Cmd::SwitchTo {
                        let h = GetLastActivePopup(h);
                        // Disabled: something modal elsewhere is in charge of it.
                        if !IsWindow(Some(h)).as_bool() || GetWindowLongW(h, GWL_STYLE) as u32 & WS_DISABLED.0 != 0 {
                            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_OK);
                            return;
                        }
                        if self.st.min_on_use != 0 {
                            let _ = ShowWindowAsync(self.hwnd, SW_MINIMIZE);
                        }
                        SwitchToThisWindow(h, true);
                        return;
                    }
                    let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
                    let _ = SetForegroundWindow(h);
                    if c == Cmd::MaxWin {
                        let _ = ShowWindowAsync(h, SW_MAXIMIZE);
                    }
                }
            }
            Cmd::Expand | Cmd::Collapse => {
                if let Some(i) = self.list().and_then(|l| l.sel.last().and_then(|k| l.row_of(*k))) {
                    self.toggle_row(i, Some(c == Cmd::Expand));
                }
            }
            Cmd::ExpandAll | Cmd::CollapseAll => {
                self.model.open.clear();
                if c == Cmd::ExpandAll {
                    let k: Vec<u64> = self.model.groups.iter().map(|g| g.key).collect();
                    self.model.open.extend(k);
                }
                self.rebuild();
                self.inv_rect(self.body());
            }
            Cmd::Group => {
                let on = !self.grouped();
                self.st.group = on as u32;
                // Groups lost to a sort come back by sorting on the name.
                if std::mem::take(&mut self.flat) && on {
                    self.sort_by(c::NAME);
                    self.save_cols();
                }
                self.dirty = true;
                self.rebuild();
                self.inv_rect(self.body());
            }
            Cmd::GoDetails => {
                if let Some(t) = self.target() {
                    self.select_pid(Page::Details, t.who.pid);
                }
            }
            Cmd::GoServices => {
                if let Some(t) = self.target() {
                    self.select_pid(Page::Services, t.who.pid);
                }
            }
            Cmd::OpenLoc => {
                if let Some(t) = self.target().filter(|t| !t.path.is_empty()) {
                    self.open_loc(t.path);
                }
            }
            Cmd::Search => {
                let q = self.sel_child_svc().map(|x| format!("{} {}", x.0, x.1)).or_else(|| self.sel_hist().map(|h| h.name.clone()));
                if let Some(q) = q {
                    self.modal.push(Box::new(move |_| {
                        let _ = actions::search_online(&q);
                    }));
                } else if let Some(t) = self.target() {
                    let q = if self.page == Page::Services { format!("{} {}", t.name, t.image) } else { format!("{} {}", t.image, t.name.trim_end_matches(|c: char| c == ')' || c.is_ascii_digit()).trim_end_matches(" (")) };
                    self.modal.push(Box::new(move |_| {
                        let _ = actions::search_online(&q);
                    }));
                }
            }
            Cmd::Props => {
                if let Some(l) = self.sel_hist().map(|h| h.launch()) {
                    self.shell(Some("properties"), &l, "");
                } else if let Some(t) = self.target() {
                    self.shell(Some("properties"), &t.path, "");
                }
            }
            Cmd::Debug => {
                let Some(t) = self.target() else { return };
                if let Err(e) = actions::debug(t.who) {
                    self.error("Unable to attach debugger", e);
                }
            }
            Cmd::Dump => self.dump(),
            Cmd::KDumpFull => self.kernel_dump(false),
            Cmd::KDumpStacks => self.kernel_dump(true),
            Cmd::DumpSettings => {
                self.cards[2] = true;
                self.go(Page::Settings);
            }
            Cmd::WaitChain => self.wait_chain(),
            Cmd::Affinity => self.affinity(),
            Cmd::Virt => {
                let Some(t) = self.target() else { return };
                let on = self.snap.as_ref().and_then(|s| s.procs.iter().find(|p| p.pid == t.who.pid)).and_then(|p| p.st.det.get()).and_then(|d| d.virt) == Some(Virt::Enabled);
                self.show_dialog(Dialog::new(
                    &format!("Do you want to change virtualization for '{}'?", t.image),
                    "Changing virtualization for a process may lead to undesired results including loss of data. You should do this only for debugging.",
                    "Change virtualization",
                    "Cancel",
                    move |a, _| {
                        if let Err(e) = actions::set_virtualization(t.who, !on) {
                            a.error("Unable to set virtualization", e);
                        }
                    },
                ));
            }
            Cmd::Prio(v) => {
                let Some(t) = self.target() else { return };
                let eco = t.eco;
                let body = if eco { "Changing the priority will turn off Efficiency mode. Do you want to continue?" } else { "Changing the priority of certain processes could cause system instability." };
                let title = format!("Do you want to change the priority of '{}'?", t.image);
                self.show_dialog(Dialog::new(&title, body, "Change priority", "Cancel", move |a, _| {
                    for p in &t.all {
                        if eco {
                            let _ = actions::set_eco(*p, false);
                        }
                        match actions::set_priority(*p, windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(v)) {
                            Err(e) => a.error("Unable to change priority", e),
                            Ok(false) if v == 0x100 => a.show_dialog(Dialog::error("Unable to change priority", "Unable to set priority to Realtime. The priority was set to High instead.")),
                            _ => {}
                        }
                    }
                    a.eng.refresh();
                }));
            }
            Cmd::OnTop => {
                self.st.on_top ^= 1;
                self.dirty = true;
                crate::win::set_topmost(self.hwnd, self.st.on_top != 0);
            }
            Cmd::MemPct(b) | Cmd::DiskPct(b) | Cmd::NetPct(b) => {
                *(match c { Cmd::MemPct(_) => &mut self.st.mem_pct, Cmd::DiskPct(_) => &mut self.st.disk_pct, _ => &mut self.st.net_pct }) = b as u32;
                self.dirty = true;
                self.inv_rect(self.body());
            }
            Cmd::ColToggle(id) => {
                if let Some(l) = self.list_mut() {
                    if let Some(k) = l.cols.iter_mut().find(|k| k.id == id) {
                        k.on = !k.on;
                    }
                    l.clamp();
                }
                self.save_cols();
                self.inv_rect(self.body());
            }
            Cmd::HideCol(id) => {
                if let Some(k) = self.list_mut().and_then(|l| l.cols.iter_mut().find(|k| k.id == id)) {
                    k.on = false;
                }
                self.save_cols();
                self.inv_rect(self.body());
            }
            Cmd::FitCol(id) => self.fit(id),
            Cmd::Columns => self.columns(),
            Cmd::Copy => {
                if let Some(s) = &self.snap {
                    set_clipboard(&self.perf.report(&s.perf, &self.st));
                }
            }
            Cmd::CopyRow => {
                let t = self.copy_rows();
                if !t.is_empty() {
                    set_clipboard(&t);
                }
            }
            Cmd::ResMon => self.shell(None, "resmon.exe", ""),
            Cmd::NetDetails => self.net_details(),
            Cmd::CpuGraph(i) => {
                self.st.cpu_graph = i as u32;
                self.pref();
            }
            Cmd::Kernel => {
                self.st.kernel ^= 1;
                self.pref();
            }
            Cmd::SideGraphs => {
                self.st.side_graphs ^= 1;
                self.pref();
            }
            Cmd::GpuSingle(b) => {
                self.st.gpu_single = b as u32;
                self.pref();
            }
            Cmd::EngineSel(k, i) => {
                self.perf.engines[k as usize & 3] = i as usize;
                self.inv_rect(self.body());
            }
            Cmd::Summary => {
                let side = matches!(self.perf.hit(self.mouse.0, self.mouse.1), PHit::Side(_) | PHit::SideBg);
                self.perf.summary = if self.perf.summary != 0 { 0 } else if side { 2 } else { 1 };
                self.layout();
                self.inv();
            }
            Cmd::View(r) => {
                self.perf.sel = r;
                self.perf.scroll = 0;
                self.inv_rect(self.body());
            }
            Cmd::OpenApp => {
                if let Some(h) = self.sel_row().and_then(|r| self.hist.get(r.idx as usize)) {
                    let l = h.launch();
                    self.shell(None, &l, "");
                }
            }
            Cmd::ClearHistory => {
                let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
                (self.st.hist_since_lo, self.st.hist_since_hi) = (t.dwLowDateTime, t.dwHighDateTime);
                self.dirty = true;
                self.hist.clear();
                crate::history::forget();
                self.load_history();
                self.rebuild();
                self.inv_rect(self.body());
            }
            Cmd::Enable => self.toggle_startup(true),
            Cmd::Disable => self.toggle_startup(false),
            Cmd::Disconnect => {
                let Some(id) = self.sel_user().map(|u| u.id) else { return };
                self.show_dialog(Dialog::new("Are you sure you want to disconnect the selected user(s)?", "", "Disconnect user", "Cancel", move |a, _| {
                    if let Err(e) = users::disconnect(id) {
                        a.error("Disconnect user", e);
                    }
                }));
            }
            Cmd::SignOut => {
                let Some(id) = self.sel_user().map(|u| u.id) else { return };
                self.show_dialog(Dialog::new("Do you want to continue?", "If you sign out a user, the user's unsaved data might be lost.", "Sign out user", "Cancel", move |a, _| {
                    if let Err(e) = users::logoff(id) {
                        a.error("Sign out user", e);
                    }
                }));
            }
            Cmd::Connect => {
                let Some(id) = self.sel_user().map(|u| u.id) else { return };
                // A password is asked for only when it turns out to be needed.
                match users::connect(id, "") {
                    Err(1326) => {}
                    r => return r.unwrap_or_else(|e| self.error("Connect", e)),
                }
                let mut d = Dialog::new("Switch user", "", "OK", "Cancel", move |a, d| {
                    if let Err(e) = users::connect(id, &d.inputs[0].1.str()) {
                        a.error("Switch user", e);
                    }
                });
                d.inputs.push(("Enter the selected user's password".into(), TextBox { password: true, ..Default::default() }));
                self.show_dialog(d);
            }
            Cmd::Message => {
                let Some(id) = self.sel_user().map(|u| u.id) else { return };
                let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                let me = expand("%USERNAME%");
                let mut title = TextBox::default();
                title.insert(&format!("Message from {me} - {} {}:{:02}", short_date(&t), t.wHour, t.wMinute));
                let mut d = Dialog::new("Send Message", "", "OK", "Cancel", move |a, d| {
                    if let Err(e) = users::message(id, &d.inputs[0].1.str(), &d.inputs[1].1.str()) {
                        a.error(&format!("Your message to user with SessionId={id} could not be sent."), e);
                    }
                });
                d.inputs = vec![("Message title:".into(), title), ("Message:".into(), TextBox::default())];
                self.show_dialog(d);
            }
            Cmd::SwitchUser => {
                let Some(id) = self.sel_user().map(|u| u.id) else { return };
                if let Err(e) = users::switch_to(id) {
                    self.error("Switch user account", e);
                }
            }
            Cmd::StopChild => {
                let Some((n, _)) = self.sel_child_svc() else { return };
                self.ctl(n, Ctl::Stop);
            }
            Cmd::ManageUsers => self.shell(None, "ms-settings:otherusers", ""),
            Cmd::SvcStart => self.svc(Ctl::Start),
            Cmd::SvcStop => self.svc(Ctl::Stop),
            Cmd::SvcRestart => self.svc(Ctl::Restart),
            Cmd::OpenServices => self.shell(None, "services.msc", ""),
            Cmd::Speed(v) => {
                self.st.speed = v as u32;
                self.eng.set_interval(self.st.interval());
                self.pref();
            }
            Cmd::Refresh => self.eng.refresh(),
            Cmd::Theme(v) => {
                self.st.theme = v as u32;
                self.dirty = true;
                self.reload_theme();
            }
            Cmd::StartPage(v) => {
                self.st.start_page = v as u32;
                self.pref();
            }
            Cmd::Reset => {
                self.show_dialog(Dialog::new("Do you want to reset all settings to default?", "This action resets all settings to default. Do you want to continue?", "Reset", "Cancel", |a, _| {
                    let win = a.st.win;
                    a.st = Settings { win, ..Default::default() };
                    for i in 0..a.lists.len() {
                        let l = &a.lists[i];
                        a.lists[i] = List::new(l.name, l.defs, l.big, 1, false, &a.st);
                        let l = &a.lists[i];
                        let (n, v) = (l.name, l.serialize());
                        a.st.set_cols(n, v);
                    }
                    a.flat = false;
                    a.eng.set_interval(a.st.interval());
                    crate::win::set_topmost(a.hwnd, false);
                    a.dirty = true;
                    a.reload_theme();
                    a.layout();
                }));
            }
            Cmd::ReplaceTm => {
                if self.swap.is_some() {
                    return;
                }
                let act = if self.replaced == replace::State::On { replace::Act::Restore } else { replace::Act::Install };
                let go = move |a: &mut App| {
                    a.swap = Some(Swap::new(act == replace::Act::Install));
                    replace::tell_to(a.hwnd.0 as isize);
                    a.layout();
                    a.inv();
                    a.eng.job(move || replace::set(act), |a, r| {
                        a.swap = None;
                        a.replaced = replace::state();
                        a.layout();
                        a.inv();
                        match r {
                            // The UAC prompt was declined.
                            Ok(()) | Err(1223) => {}
                            Err(replace::ERROR_VIRUS_INFECTED) => a.show_dialog(Dialog::error("Your antivirus blocked this app", "The change was undone. Task Manager still works.")),
                            Err(e) => a.error("Replace Task Manager", e),
                        }
                    })
                };
                match &self.replaced {
                    replace::State::Other(v) => {
                        let msg = format!("Windows opens {v} instead of Task Manager. Restore brings that app back.");
                        self.show_dialog(Dialog::new("Replace the current app?", &msg, "Replace", "Cancel", move |a, _| go(a)));
                    }
                    _ => go(self),
                }
            }
            Cmd::Feedback => self.shell(None, if self.page == Page::Settings { "feedback-hub:?tabid=2&origin=taskmanager" } else { "feedback-hub:?contextId=122" }, ""),
            Cmd::Exit => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Cmd::Restore => crate::win::restore(self.hwnd),
            Cmd::Admin => {
                self.save();
                let page = PAGES.iter().position(|p| *p == self.page).unwrap_or(0);
                self.modal.push(Box::new(move |h| {
                    if actions::relaunch_admin(&format!("--replace --page {page}")).is_ok() {
                        unsafe {
                            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }));
            }
        }
    }
    fn pref(&mut self) {
        self.dirty = true;
        self.layout();
        self.inv_rect(self.body());
    }
    fn fit(&mut self, id: u16) {
        let texts: Vec<(String, bool)> = {
            let (Some(l), Some(s)) = (self.list(), self.snap.as_deref()) else { return };
            l.rows
                .iter()
                .filter(|r| r.kind != Kind::Group)
                .map(|r| {
                    let c = self.any_cell(r, id, s);
                    (c.text.into_owned(), c.icon.is_some())
                })
                .collect()
        };
        let mut w = 0f32;
        for (t, i) in &texts {
            w = w.max(self.tx.width(t, font::UI) + if *i { 46.0 * self.s } else { 0.0 });
        }
        let s = self.s;
        let big = self.list().is_some_and(|l| l.big);
        let hw = self.list().map(|l| l.def(id).title).unwrap_or("");
        let hw = self.tx.width(hw, font::UI);
        if let Some(k) = self.list_mut().and_then(|l| l.cols.iter_mut().find(|k| k.id == id)) {
            k.w = ((w.max(hw) / s) as i32 + if big && id == c::NAME { 26 } else { 16 }).clamp(30, 1200);
        }
        self.save_cols();
        self.inv_rect(self.body());
    }
    fn any_cell(&self, r: &Row, id: u16, s: &Snap) -> Cell {
        match self.page {
            Page::Processes => self.model.cell(r, id, s, &self.st, &self.th),
            Page::Users => user_cell(s, &self.model, r, id, &self.st, &self.th, Some(0)),
            Page::Details => detail_cell(&s.procs[r.idx as usize], id, s, &self.st),
            Page::Services => service_cell(s, r, id, Some(0)),
            Page::Startup => Self::start_cell(&self.start[r.idx as usize], id, Some(s)),
            Page::AppHistory => self.hist[r.idx as usize].cell(id, 0),
            _ => Cell::default(),
        }
    }
    fn copy_rows(&self) -> String {
        let (Some(l), Some(s)) = (self.list(), self.snap.as_deref()) else { return String::new() };
        let ids: Vec<u16> = l.cols.iter().filter(|c| c.on).map(|c| c.id).collect();
        let mut o = String::new();
        for r in l.rows.iter().filter(|r| l.sel.contains(&r.key)) {
            let v: Vec<String> = ids.iter().map(|&i| self.any_cell(r, i, s).text.into_owned()).collect();
            o += &v.join("\t");
            o += "\r\n";
        }
        o.trim_end().into()
    }
    fn net_details(&mut self) {
        let Some(s) = &self.snap else { return };
        // One column per adapter under a list of properties.
        let mut b: Vec<Vec<String>> = Vec::new();
        for (k, n) in s.perf.nets.iter().enumerate() {
            let u = |v: f64| if n.link > 0 { format!("{:.2}%", v / n.link as f64 * 100.0) } else { "0%".into() };
            let iv = n.interval;
            for (i, (l, v)) in [
                ("Property", n.alias.clone()),
                ("Network utilization", u(n.send.max(n.recv))),
                ("Link speed", bits(n.link as f64)),
                ("State", if n.up { "Connected".into() } else { "Disconnected".into() }),
                ("Bytes sent throughput", u(n.send)),
                ("Bytes received throughput", u(n.recv)),
                ("Bytes throughput", u(n.send + n.recv)),
                ("Bytes sent", commas(n.bytes.0)),
                ("Bytes received", commas(n.bytes.1)),
                ("Bytes", commas(n.bytes.0 + n.bytes.1)),
                ("Bytes sent per interval", commas(iv[0])),
                ("Bytes received per interval", commas(iv[1])),
                ("Bytes per interval", commas(iv[0] + iv[1])),
                ("Unicasts sent", commas(n.pkts.0)),
                ("Unicasts received", commas(n.pkts.1)),
                ("Unicasts", commas(n.pkts.0 + n.pkts.1)),
                ("Unicasts sent per interval", commas(iv[2])),
                ("Unicasts received per interval", commas(iv[3])),
                ("Unicasts per interval", commas(iv[2] + iv[3])),
                ("Nonunicasts sent", commas(n.nuc.0)),
                ("Nonunicasts received", commas(n.nuc.1)),
                ("Nonunicasts", commas(n.nuc.0 + n.nuc.1)),
                ("Nonunicasts sent per interval", commas(iv[4])),
                ("Nonunicasts received per interval", commas(iv[5])),
                ("Nonunicasts per interval", commas(iv[4] + iv[5])),
            ]
            .into_iter()
            .enumerate()
            {
                if k == 0 {
                    b.push(vec![l.into()]);
                }
                b[i].push(v);
            }
        }
        let mut d = Dialog::info("Network Details", "", "OK");
        d.table = b;
        self.show_dialog(d);
    }
    pub fn save(&mut self) {
        self.dirty = false;
        self.st.save();
    }
    pub fn autosave(&mut self) {
        if self.dirty {
            self.save();
        }
    }
    pub fn load_app_icon(&mut self) {
        let px = self.icon_px;
        self.app_icon = crate::sys::icons::own(crate::sys::icons::tm::APP, px);
    }
    pub fn needs_tick(&self) -> bool {
        self.dlg.as_ref().is_some_and(|d| d.busy)
    }
    pub fn text_focus(&self) -> bool {
        self.search.focus || self.dlg.as_ref().is_some_and(|d| d.inputs.iter().any(|i| i.1.focus))
    }
}
type PCWSTR_ = windows::core::PCWSTR;
fn draw_bubble(cx: &mut Cx, r: Rect, l: &[String]) {
    dialog::bubble(cx, r);
    for (i, t) in l.iter().enumerate() {
        cx.tx.draw_top(cx.cv, Rect::new(r.x + cx.d(10), r.y + cx.d(7 + 16 * i as i32), r.w, cx.d(16)), t, font::X12, dialog::ink(cx.th, 0), Al::L);
    }
}
fn mid(r: Rect) -> (f32, f32) {
    (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0)
}
fn cx_th(t: &Theme) -> &Theme {
    t
}
#[allow(unused_imports)]
use model as _;
