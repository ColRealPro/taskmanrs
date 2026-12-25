//! Colours. The chart values are the ones in the system's CHARTVIEW and
//! TASKMANAGER theme classes; the rest come from the WinUI resource set.
use crate::gfx::Color;
use crate::sys::util::Key;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

#[derive(Clone, Copy, PartialEq)]
pub struct Chart {
    pub line: Color,
    pub fill: Color,
}
#[derive(Clone, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub mica: bool,
    /// Solid fallback painted where Mica would be.
    pub base: Color,
    pub bg: Color,
    pub text: Color,
    /// Row text in DirectUI lists.
    pub cell: Color,
    pub dim: Color,
    pub disabled: Color,
    pub line: Color,
    pub hover: Color,
    pub sel: Color,
    pub sel_hover: Color,
    pub nav_hover: Color,
    pub nav_sel: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub heat: [Color; 2],
    pub heat_hover: [Color; 2],
    pub heat_line: [Color; 2],
    pub heat_line_hover: [Color; 2],
    /// Column rule drawn over any plain row background
    pub rule: Color,
    pub card: Color,
    pub card_hover: Color,
    pub card_line: Color,
    pub ctl: Color,
    pub ctl_hover: Color,
    pub ctl_line: Color,
    pub flyout: Color,
    pub scroll_track: Color,
    pub scroll: Color,
    pub cpu: Chart,
    pub mem: Chart,
    pub disk: Chart,
    pub net: Chart,
    pub gpu: Chart,
    pub grid: Color,
    pub border: Color,
    pub label: Color,
    pub leaf: Color,
    pub chev: Color,
    pub critical: Color,
}

const PERSONAL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

pub fn system_dark() -> bool {
    Key::open(HKEY_CURRENT_USER, PERSONAL).and_then(|k| k.u32("AppsUseLightTheme")) == Some(0)
}
fn transparency() -> bool {
    Key::open(HKEY_CURRENT_USER, PERSONAL).and_then(|k| k.u32("EnableTransparency")) != Some(0)
}
/// light3, light2, light1, base, dark1, dark2, dark3
fn palette() -> [Color; 7] {
    let d = [0x99ebff, 0x4cc2ff, 0x0091f8, 0x0078d4, 0x0067c0, 0x003e92, 0x001a68].map(Color::rgb);
    let Some((_, b)) = Key::open(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent").and_then(|k| k.bytes("AccentPalette")) else { return d };
    if b.len() < 28 {
        return d;
    }
    std::array::from_fn(|i| Color::rgb((b[i * 4] as u32) << 16 | (b[i * 4 + 1] as u32) << 8 | b[i * 4 + 2] as u32))
}

impl Theme {
    pub fn load(mode: u32) -> Theme {
        let dark = match mode { 1 => false, 2 => true, _ => system_dark() };
        let p = palette();
        let mica = transparency();
        let c = Color::rgb;
        let ch = |l, f| Chart { line: c(l), fill: c(f) };
        let w = |a: f32| Color::rgb(0xffffff).alpha(a);
        let k = |a: f32| Color::rgb(0).alpha(a);
        if dark {
            let bg = c(0x191919);
            let heat = |a: f32, over: Color| p[5].alpha(a).over(over);
            Theme {
                dark,
                mica,
                base: c(0x202020),
                bg,
                text: c(0xffffff),
                cell: c(0xffffff),
                dim: c(0xcdcdcd),
                disabled: c(0x6d6d6d),
                line: c(0x2d2d2d),
                hover: c(0x272727),
                sel: c(0x323232),
                sel_hover: c(0x383838),
                nav_hover: w(0.06),
                nav_sel: w(0.0605),
                accent: p[1],
                on_accent: c(0),
                heat: [heat(0.31, bg), heat(0.70, bg)],
                heat_hover: [heat(0.36, c(0x272727)), heat(0.72, c(0x272727))],
                heat_line: [c(0x404040).alpha(0.515).over(heat(0.31, bg)), c(0x4a4a4a).alpha(0.42).over(heat(0.70, bg))],
                heat_line_hover: [c(0x4b4b4b).alpha(0.53).over(heat(0.36, c(0x272727))), c(0x565656).alpha(0.42).over(heat(0.72, c(0x272727)))],
                rule: w(0.0875),
                card: w(0.0512),
                card_hover: w(0.0837),
                card_line: k(0.10),
                ctl: w(0.0605),
                ctl_hover: w(0.0837),
                ctl_line: w(0.0698),
                flyout: c(0x2c2c2c),
                scroll_track: c(0x171717),
                scroll: c(0x959595),
                cpu: ch(0x39b8e3, 0x00566e),
                mem: ch(0x5c9efa, 0x00225c),
                disk: ch(0x84c718, 0x4b7500),
                net: ch(0xf5628e, 0x82002f),
                gpu: ch(0xde68f2, 0x7d008a),
                grid: c(0x2c2c2c),
                border: c(0x757575),
                label: c(0x8f8f8f),
                leaf: c(0x6ccb5f),
                chev: c(0xd9d9d9),
                critical: c(0xff99a4),
            }
        } else {
            let bg = c(0xffffff);
            let heat = |a: f32, over: Color| p[0].alpha(a).over(over);
            Theme {
                dark,
                mica,
                base: c(0xf3f3f3),
                bg,
                text: c(0x1a1a1a),
                cell: c(0x1a1a1a),
                dim: c(0x5c5c5c),
                disabled: c(0xa0a0a0),
                line: c(0xe5e5e5),
                hover: c(0xf5f5f5),
                sel: c(0xe9e9e9),
                sel_hover: c(0xe3e3e3),
                nav_hover: k(0.0373),
                nav_sel: k(0.0373),
                accent: p[4],
                on_accent: c(0xffffff),
                heat: [heat(0.38, bg), heat(0.85, bg)],
                heat_hover: [heat(0.48, c(0xf5f5f5)), heat(0.92, c(0xf5f5f5))],
                heat_line: [k(0.06).over(heat(0.38, bg)), k(0.08).over(heat(0.85, bg))],
                heat_line_hover: [k(0.06).over(heat(0.48, c(0xf5f5f5))), k(0.08).over(heat(0.92, c(0xf5f5f5)))],
                rule: k(0.102),
                card: w(0.70),
                card_hover: Color::rgb(0xf9f9f9).alpha(0.5),
                card_line: k(0.0578),
                ctl: w(0.70),
                ctl_hover: Color::rgb(0xf9f9f9).alpha(0.5),
                ctl_line: k(0.0578),
                flyout: c(0xf9f9f9),
                scroll_track: c(0xfafafa),
                scroll: c(0x868686),
                cpu: ch(0x006f91, 0x38bfef),
                mem: ch(0x095bde, 0x4c9aff),
                disk: ch(0x4a7500, 0x7ddb0a),
                net: ch(0xbf174f, 0xf36d92),
                gpu: ch(0x7e13f0, 0xa564ff),
                grid: c(0xebebeb),
                border: c(0x757575),
                label: c(0x707070),
                leaf: c(0x0f7b0f),
                chev: c(0x444444),
                critical: c(0xc42b1c),
            }
        }
    }
}
