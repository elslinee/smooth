//! Start and search are one panel: typing turns the first into the second.
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};

const PAD: f32 = 18.0;
const COLS: usize = 6;
const TILE: f32 = 92.0;
pub const ROWS: usize = 7;
const ROW: f32 = 50.0;
const FILTER_H: f32 = 34.0;
const LIST_ROW: f32 = 44.0;
const LETTER_HEAD: f32 = 30.0;
const LETTER_TILE: f32 = 48.0;
/// The card next to the results: its picture, names and button, and a line for everything else that can be done.
const CARD: f32 = 198.0;
const LINE: f32 = 34.0;

const FILTERS: [AppFilter; 6] = [AppFilter::All, AppFilter::Games, AppFilter::Dev, AppFilter::Internet, AppFilter::Media, AppFilter::System];

fn filter_label(f: AppFilter) -> &'static str {
    match f {
        AppFilter::All => tr("All"),
        AppFilter::Games => tr("Games"),
        AppFilter::Dev => tr("Dev"),
        AppFilter::Internet => tr("Internet"),
        AppFilter::Media => tr("Media"),
        AppFilter::System => tr("System"),
    }
}

const LETTERS: [char; 27] = [
    '#', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z',
];

/// What is pinned in Start: the user's choice, or else the taskbar's pins.
pub fn pinned(st: &State) -> Vec<String> {
    match &st.cfg.bar.start_pins {
        Some(p) => p.clone(),
        None => st.pins().to_vec(),
    }
}
/// The apps listed below the pins.
fn listed(st: &State) -> &[smooth_platform::apps::App] {
    if st.cfg.search.all_apps {
        &st.apps
    } else {
        &[]
    }
}
fn searching(st: &State) -> bool {
    !st.draft(Field::Search).trim().is_empty()
}
fn recent(st: &State) -> usize {
    if st.cfg.search.recent {
        st.recent.len().min(6)
    } else {
        0
    }
}
fn downloads_path() -> String {
    std::env::var("USERPROFILE").map(|u| format!("{u}\\Downloads")).unwrap_or_else(|_| "shell:Downloads".into())
}
fn app_letter(name: &str) -> char {
    match name.trim().chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
        _ => '#',
    }
}
fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}
fn app_category(app: &smooth_platform::apps::App) -> AppFilter {
    if app.id.starts_with("steam:") {
        return AppFilter::Games;
    }
    let hay = format!("{} {} {}", app.name, app.target, app.place).to_ascii_lowercase();
    if has_any(
        &hay,
        &[
            "steam",
            "epic games",
            "epicgames",
            "riot",
            "valorant",
            "league of legends",
            "ubisoft",
            "ea app",
            "battle.net",
            "xbox",
            "minecraft",
            "roblox",
            "gog galaxy",
            "playnite",
            "rockstar",
            "geforce",
            "bluestacks",
            "curseforge",
            "path of exile",
            "game pass",
        ],
    ) {
        return AppFilter::Games;
    }
    if has_any(
        &hay,
        &[
            "visual studio",
            "vs code",
            "vscode",
            "code.exe",
            "antigravity",
            "cursor",
            "windsurf",
            "terminal",
            "powershell",
            "command prompt",
            "cmd.exe",
            "git",
            "github",
            "docker",
            "jetbrains",
            "intellij",
            "webstorm",
            "pycharm",
            "clion",
            "rider",
            "android studio",
            "node.js",
            "python",
            "rust",
            "postman",
            "insomnia",
            "dbeaver",
            "pgadmin",
            "wsl",
            "ubuntu",
            "debian",
            "putty",
            "winscp",
            "filezilla",
            "sublime",
            "neovim",
            "notepad++",
            "wireshark",
        ],
    ) {
        return AppFilter::Dev;
    }
    if has_any(
        &hay,
        &[
            "chrome",
            "edge",
            "firefox",
            "brave",
            "opera",
            "vivaldi",
            "arc",
            "zen browser",
            "discord",
            "whatsapp",
            "telegram",
            "slack",
            "teams",
            "zoom",
            "messenger",
            "signal",
            "skype",
            "free download manager",
            "\\fdm",
            "internet download",
            "qbittorrent",
            "utorrent",
            "outlook",
            "thunderbird",
            "anydesk",
            "teamviewer",
            "parsec",
            "moonlight",
            "rustdesk",
            "tailscale",
            "cloudflare",
            "vpn",
        ],
    ) {
        return AppFilter::Internet;
    }
    if has_any(
        &hay,
        &[
            "spotify",
            "aeri",
            "youtube music",
            "itunes",
            "apple music",
            "vlc",
            "mpv",
            "potplayer",
            "mpc-hc",
            "obs",
            "streamlabs",
            "photoshop",
            "premiere",
            "after effects",
            "illustrator",
            "lightroom",
            "davinci",
            "blender",
            "figma",
            "audacity",
            "paint",
            "photos",
            "media player",
            "movies",
            "capcut",
            "gimp",
            "inkscape",
            "krita",
            "kdenlive",
            "handbrake",
            "sharex",
            "clipchamp",
            "sound recorder",
            "camera",
        ],
    ) {
        return AppFilter::Media;
    }
    if has_any(
        &hay,
        &[
            "settings",
            "control panel",
            "task manager",
            "file explorer",
            "explorer",
            "notepad",
            "calculator",
            "snipping",
            "pc manager",
            "nvidia",
            "amd",
            "intel",
            "registry",
            "device manager",
            "defender",
            "security",
            "clock",
            "weather",
            "microsoft store",
            "powertoys",
            "rustyfiles",
            "disk",
            "defragment",
            "event viewer",
            "services",
            "system information",
            "character map",
            "magnifier",
            "narrator",
            "remote desktop",
            "windows backup",
            "windows tools",
            "quick assist",
            "get help",
            "msi afterburner",
            "hwinfo",
            "cpu-z",
            "gpu-z",
            "crystaldisk",
            "7-zip",
            "winrar",
            "everything",
        ],
    ) {
        return AppFilter::System;
    }
    AppFilter::All
}
fn filtered_apps(st: &State) -> Vec<&smooth_platform::apps::App> {
    let mut v: Vec<&smooth_platform::apps::App> = listed(st)
        .iter()
        .filter(|a| st.start_filter == AppFilter::All || app_category(a) == st.start_filter)
        .filter(|a| st.start_letter.is_none_or(|ch| app_letter(&a.name) == ch))
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}
fn list_groups<'a>(apps: &[&'a smooth_platform::apps::App]) -> Vec<(char, Vec<&'a smooth_platform::apps::App>)> {
    let mut groups: Vec<(char, Vec<&'a smooth_platform::apps::App>)> = vec![];
    for &app in apps {
        let ch = app_letter(&app.name);
        if let Some(last) = groups.last_mut().filter(|g| g.0 == ch) {
            last.1.push(app);
        } else {
            groups.push((ch, vec![app]));
        }
    }
    groups
}
fn apps_content_height(st: &State, apps: &[&smooth_platform::apps::App]) -> f32 {
    if apps.is_empty() {
        return 110.0;
    }
    match st.start_layout {
        AppLayout::Grid => apps.len().div_ceil(COLS) as f32 * TILE,
        AppLayout::List => {
            let groups = list_groups(apps);
            groups.iter().map(|(_, items)| LETTER_HEAD + items.len() as f32 * LIST_ROW).sum()
        }
    }
}
fn body_height(st: &State) -> f32 {
    match st.start_view {
        StartView::Home => {
            let pins = pinned(st).len().div_ceil(COLS).max(1) as f32 * TILE;
            let rec = if recent(st) > 0 { 34.0 + recent(st).div_ceil(2) as f32 * 48.0 } else { 0.0 };
            let apps = if listed(st).is_empty() {
                0.0
            } else {
                let items = filtered_apps(st);
                34.0 + FILTER_H + apps_content_height(st, &items)
            };
            30.0 + pins + rec + apps
        }
        StartView::All => {
            let items = filtered_apps(st);
            34.0 + FILTER_H + apps_content_height(st, &items)
        }
        StartView::Letters => 34.0 + LETTERS.len().div_ceil(COLS) as f32 * LETTER_TILE,
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    if searching(st) {
        let list = (st.results.len().min(ROWS) as f32 * ROW).max(CARD + 3.0 * LINE);
        // Enough for any of them, so that it stays as it is while going through the list.
        let list = st.results.iter().take(ROWS).map(|h| CARD + h.more.len() as f32 * LINE).fold(list, f32::max);
        return (800.0f32.min(ctx.w - 24.0), PAD + 48.0 + 12.0 + list + 12.0 + 20.0 + PAD);
    }
    let list = match st.start_view {
        StartView::Home => {
            let pins = pinned(st).len().div_ceil(COLS).clamp(1, 3) as f32;
            let rec = if st.cfg.search.recent { st.recent.len().min(6).div_ceil(2) as f32 } else { 0.0 };
            let apps = if listed(st).is_empty() { 0.0 } else { 34.0 + FILTER_H + 2.4 * TILE };
            30.0 + pins * TILE + if rec > 0.0 { 34.0 + rec * 48.0 } else { 0.0 } + apps
        }
        StartView::All => 500.0,
        StartView::Letters => 34.0 + LETTERS.len().div_ceil(COLS) as f32 * LETTER_TILE + 12.0,
    };
    (640.0, (PAD + 48.0 + 12.0 + list + 10.0 + 40.0 + PAD).min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let top = a.cut_top(48.0);
    ui.field(top, Field::Search, tr("Search apps, files and the web"), Some(g::SEARCH), 15.0);
    a.cut_top(12.0);
    if searching(st) {
        return results(ui, a);
    }
    let mut foot = a.cut_bottom(40.0);
    a.cut_bottom(10.0);
    ui.out.body = Some((a, body_height(st)));

    let me = foot.cut_left(220.0);
    let pic = rect(me.x, me.cy() - 15.0, 30.0, 30.0);
    ui.p.fill(pic, 15.0, c.accent);
    let name = if st.user.is_empty() { &st.cfg.general.name } else { &st.user };
    let initial: String = name.chars().next().unwrap_or('S').to_uppercase().collect();
    ui.center(&initial, pic, 13.5, 600, c.on_accent);
    ui.text(name, rect(pic.right() + 10.0, me.y, me.w - 40.0, me.h), 13.0, 600, c.text);
    ui.spot(me.inset(-4.0, 1.0), tr("Account settings"), 16.0, Act::Url("ms-settings:yourinfo".into()));
    for (gl, l, act) in [
        // Behind a menu, so that no single click turns the computer off.
        (g::POWER, tr("Power"), Act::Open(What::Menu(Menu::Power))),
        (g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
        (g::SETTINGS, tr("Windows settings"), Act::Url("ms-settings:".into())),
        (g::DOWNLOAD, tr("Downloads"), Act::Url(downloads_path())),
        (g::FOLDER, tr("File Explorer"), Act::Url("explorer.exe".into())),
    ] {
        let b = foot.cut_right(40.0);
        ui.icon_button(b.center(36.0, 36.0), gl, l, act).tip = Some(l.into());
    }
}

fn chip(ui: &mut Ui, r: Rect, label: &str, active: bool, act: Act) {
    let c = ui.c;
    if active {
        ui.p.fill(r, 12.0, c.accent);
    } else {
        ui.p.fill(r, 12.0, c.well);
    }
    ui.center(label, r, 11.5, if active { 600 } else { 400 }, if active { c.on_accent } else { c.dim });
    let s = ui.spot(r, label, 12.0, act);
    s.role = Role::Radio(active);
}

fn tile(ui: &mut Ui, r: Rect, id: &str, draggable: bool) {
    let name = ui.st.app_name(id);
    let q = r.inset(4.0, 3.0);
    if draggable && ui.st.start_drag.as_deref() == Some(id) {
        ui.p.fill(q, 16.0, ui.c.accent.alpha(0.22));
    }
    let s = ui.spot(q, &name, 16.0, Act::Launch(id.into()));
    s.alt = Act::Open(What::Menu(Menu::StartApp(id.into())));
    if draggable {
        s.drag = Some(id.into());
    }
    let key = ui.st.cfg.bar.icons.get(id).map_or(id, |s| s.as_str());
    ui.picture(&IconRef::App(key.into()), rect(q.cx() - 20.0, q.y + 12.0, 40.0, 40.0));
    ui.center(&name, rect(q.x + 5.0, q.bottom() - 28.0, q.w - 10.0, 20.0), 12.0, 400, ui.c.text);
}

fn app_row(ui: &mut Ui, r: Rect, id: &str) {
    let name = ui.st.app_name(id);
    let mut q = r.inset(4.0, 2.0);
    let s = ui.spot(q, &name, 12.0, Act::Launch(id.into()));
    s.alt = Act::Open(What::Menu(Menu::StartApp(id.into())));
    q.cut_left(8.0);
    let key = ui.st.cfg.bar.icons.get(id).map_or(id, |s| s.as_str());
    ui.picture(&IconRef::App(key.into()), q.cut_left(30.0).center(26.0, 26.0));
    q.cut_left(10.0);
    ui.text(&name, q, 13.0, 400, ui.c.text);
}

fn draw_apps_header(ui: &mut Ui, mut h: Rect, back: bool, count: usize) {
    let (st, c) = (ui.st, ui.c);
    h = h.inset(4.0, 0.0);
    if back {
        let bw = ui.p.measure(tr("Back"), 12.0, 600) + 34.0;
        let br = h.cut_left(bw).center(bw, 26.0);
        ui.p.fill(br, 13.0, c.well);
        let mut bi = br.inset(8.0, 0.0);
        ui.p.icon(g::LEFT, bi.cut_left(14.0), 11.0, c.dim);
        ui.center(tr("Back"), bi, 12.0, 600, c.text);
        ui.spot(br, tr("Back"), 13.0, Act::StartView(StartView::Home));
        h.cut_left(10.0);
    }

    // Right controls: Grid/List toggle + A-Z letter jump
    let is_list = st.start_layout == AppLayout::List;
    let mode_label = if is_list { tr("Grid") } else { tr("List") };
    let mode_w = ui.p.measure(mode_label, 11.5, 600) + 22.0;
    let mode_r = h.cut_right(mode_w).center(mode_w, 24.0);
    chip(ui, mode_r, mode_label, false, Act::StartLayout(if is_list { AppLayout::Grid } else { AppLayout::List }));
    h.cut_right(6.0);

    let az_w = ui.p.measure("A–Z", 11.5, 600) + 22.0;
    let az_r = h.cut_right(az_w).center(az_w, 24.0);
    chip(ui, az_r, "A–Z", st.start_letter.is_some(), Act::StartView(StartView::Letters));
    h.cut_right(8.0);

    let title = format!("{} ({count})", tr("All apps"));
    ui.text(&title, h.inset(2.0, 0.0), 13.0, 600, c.dim);
}

fn draw_filter_bar(ui: &mut Ui, mut r: Rect) {
    let st = ui.st;
    r = r.inset(4.0, 4.0);
    for filter in FILTERS {
        let label = filter_label(filter);
        let w = ui.p.measure(label, 11.5, 600) + 22.0;
        if r.w < w {
            break;
        }
        let b = r.cut_left(w);
        chip(ui, b, label, st.start_filter == filter, Act::StartFilter(filter));
        r.cut_left(6.0);
    }
    if let Some(ch) = st.start_letter {
        let tag = format!("{ch} ×");
        let w = ui.p.measure(&tag, 11.5, 600) + 20.0;
        if r.w >= w {
            let b = r.cut_right(w);
            chip(ui, b, &tag, true, Act::StartLetter(None));
        }
    }
}

fn draw_apps_content(ui: &mut Ui, a: &mut Rect, apps: &[&smooth_platform::apps::App]) {
    let (st, c) = (ui.st, ui.c);
    if apps.is_empty() {
        ui.empty(a.cut_top(110.0), g::SEARCH, tr("No apps match this filter"), "");
        return;
    }
    match st.start_layout {
        AppLayout::Grid => {
            for row in apps.chunks(COLS) {
                for (app, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
                    tile(ui, r, &app.id, false);
                }
            }
        }
        AppLayout::List => {
            for (ch, items) in list_groups(apps) {
                let hr = a.cut_top(LETTER_HEAD).inset(4.0, 2.0);
                let badge = rect(hr.x, hr.y, 32.0, hr.h);
                ui.center(&ch.to_string(), badge, 13.0, 600, c.accent);
                ui.spot(badge, &ch.to_string(), 8.0, Act::StartView(StartView::Letters));
                for app in items {
                    app_row(ui, a.cut_top(LIST_ROW), &app.id);
                }
            }
        }
    }
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    match st.start_view {
        StartView::Home => {
            let mut ph = a.cut_top(30.0).inset(4.0, 0.0);
            if !listed(st).is_empty() {
                let label = format!("{} ›", tr("All apps"));
                let w = ui.p.measure(&label, 11.5, 600) + 22.0;
                let btn = ph.cut_right(w).center(w, 24.0);
                chip(ui, btn, &label, false, Act::StartView(StartView::All));
            }
            ui.text(tr("Pinned"), ph.inset(2.0, 0.0), 13.0, 600, c.dim);
            let pins = pinned(st);
            if pins.is_empty() {
                ui.text(tr("Right-click an app to pin it here"), a.cut_top(TILE).inset(6.0, 0.0), 13.0, 400, c.faint);
            }
            for row in pins.chunks(COLS) {
                for (id, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
                    tile(ui, r, id, true);
                }
            }
            if recent(st) > 0 {
                ui.text(tr("Recent"), a.cut_top(34.0).inset(6.0, 0.0), 13.0, 600, c.dim);
                for row in st.recent[..recent(st)].chunks(2) {
                    for ((name, path), mut r) in row.iter().zip(a.cut_top(48.0).columns(2, 6.0)) {
                        r = r.inset(2.0, 2.0);
                        ui.spot(r, name, 12.0, Act::Url(path.clone())).alt = Act::Open(What::Menu(Menu::File(path.clone())));
                        r.cut_left(8.0);
                        ui.picture(&IconRef::File(path.clone()), r.cut_left(28.0).center(26.0, 26.0));
                        r.cut_left(10.0);
                        ui.text(name, r, 12.5, 400, c.text);
                    }
                }
            }
            if !listed(st).is_empty() {
                let items = filtered_apps(st);
                draw_apps_header(ui, a.cut_top(34.0), false, items.len());
                draw_filter_bar(ui, a.cut_top(FILTER_H));
                draw_apps_content(ui, &mut a, &items);
            }
        }
        StartView::All => {
            let items = filtered_apps(st);
            draw_apps_header(ui, a.cut_top(34.0), true, items.len());
            draw_filter_bar(ui, a.cut_top(FILTER_H));
            draw_apps_content(ui, &mut a, &items);
        }
        StartView::Letters => {
            let mut h = a.cut_top(34.0).inset(4.0, 0.0);
            let bw = ui.p.measure(tr("Back"), 12.0, 600) + 34.0;
            let br = h.cut_left(bw).center(bw, 26.0);
            ui.p.fill(br, 13.0, c.well);
            let mut bi = br.inset(8.0, 0.0);
            ui.p.icon(g::LEFT, bi.cut_left(14.0), 11.0, c.dim);
            ui.center(tr("Back"), bi, 12.0, 600, c.text);
            ui.spot(br, tr("Back"), 13.0, Act::StartView(StartView::All));
            h.cut_left(10.0);
            ui.text(tr("Jump to letter"), h, 13.0, 600, c.dim);

            let available: std::collections::HashSet<char> = listed(st)
                .iter()
                .filter(|app| st.start_filter == AppFilter::All || app_category(app) == st.start_filter)
                .map(|app| app_letter(&app.name))
                .collect();
            for row in LETTERS.chunks(COLS) {
                for (&ch, r) in row.iter().zip(a.cut_top(LETTER_TILE).columns(COLS, 6.0)) {
                    let q = r.inset(3.0, 4.0);
                    let has = available.contains(&ch);
                    let active = st.start_letter == Some(ch);
                    if active {
                        ui.p.fill(q, 12.0, c.accent);
                    } else if has {
                        ui.p.fill(q, 12.0, c.card);
                    }
                    let color = if active {
                        c.on_accent
                    } else if has {
                        c.text
                    } else {
                        c.faint
                    };
                    ui.center(&ch.to_string(), q, 15.0, if has { 600 } else { 400 }, color);
                    if has {
                        ui.spot(q, &ch.to_string(), 12.0, Act::StartLetter(Some(ch)));
                    }
                }
            }
        }
    }
}

fn results(ui: &mut Ui, mut a: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut foot = a.cut_bottom(20.0);
    for (key, what) in [("Enter", tr("Open")), ("Ctrl + Enter", tr("As administrator")), ("↑ ↓", tr("Choose")), ("Esc", tr("Close"))] {
        let w = ui.p.measure(key, 11.0, 600) + 12.0;
        let k = foot.cut_left(w);
        ui.p.fill(k, 6.0, c.track);
        ui.center(key, k, 11.0, 600, c.dim);
        foot.cut_left(7.0);
        let w = ui.p.measure(what, 11.5, 400) + 18.0;
        ui.text(what, foot.cut_left(w), 11.5, 400, c.faint);
    }
    a.cut_bottom(12.0);
    let mut side = a.cut_right(a.w * 0.4);
    a.cut_right(14.0);
    if st.results.is_empty() {
        ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Search));
        return;
    }
    for (i, h) in st.results.iter().take(ROWS).enumerate() {
        let r = a.cut_top(ROW);
        let q = r.inset(0.0, 1.5);
        if i == st.selected {
            ui.out.ring = Some((q, 13.0));
        }
        let s = ui.spot(q, &format!("{}. {}", h.title, h.kind), 13.0, Act::Result(i));
        s.role = Role::Radio(i == st.selected);
        s.alt = match (&h.act, &h.icon) {
            (Act::Launch(id), _) => Act::Open(What::Menu(Menu::StartApp(id.clone()))),
            (_, IconRef::File(p)) => Act::Open(What::Menu(Menu::File(p.clone()))),
            _ => Act::None,
        };
        let mut r = q.inset(10.0, 0.0);
        ui.picture(&h.icon, r.cut_left(30.0).center(28.0, 28.0));
        r.cut_left(12.0);
        let w = ui.p.measure(h.kind, 11.5, 400) + 4.0;
        ui.right(h.kind, r.cut_right(w), 11.5, 400, c.faint);
        r.cut_right(8.0);
        if h.sub.is_empty() {
            ui.text(&h.title, r, 13.5, 600, c.text);
        } else {
            ui.text(&h.title, rect(r.x, r.y + 5.0, r.w, 20.0), 13.5, 600, c.text);
            ui.text(&h.sub, rect(r.x, r.y + 24.0, r.w, 17.0), 11.5, 400, c.dim);
        }
    }
    let Some(h) = st.results.get(st.selected) else { return };
    ui.card(side);
    side = side.inset(14.0, 16.0);
    let file = matches!(h.icon, IconRef::File(_));
    let pic = side.cut_top(if file { 76.0 } else { 62.0 });
    match &h.icon {
        IconRef::File(p) => ui.picture(&IconRef::File(format!("preview:{p}")), pic.center(110.0, 72.0)),
        i => ui.picture(i, pic.center(58.0, 58.0)),
    }
    side.cut_top(10.0);
    ui.center(&h.title, side.cut_top(24.0), 16.0, 600, c.text);
    ui.center(if h.sub.is_empty() { h.kind } else { &h.sub }, side.cut_top(20.0), 12.0, 400, c.dim);
    side.cut_top(12.0);
    ui.button(side.cut_top(36.0), None, tr("Open"), Kind::Primary, Act::Result(st.selected));
    for (gl, l, act) in &h.more {
        if side.h < LINE {
            break;
        }
        side.cut_top(2.0);
        let mut r = side.cut_top(32.0);
        let bad = *gl == g::DELETE;
        ui.spot(r, l, 10.0, act.clone());
        r.cut_left(10.0);
        ui.p.icon(*gl, r.cut_left(18.0), 14.0, if bad { c.bad } else { c.dim });
        r.cut_left(10.0);
        ui.text(l, r, 13.0, 400, if bad { c.bad } else { c.text });
    }
}
