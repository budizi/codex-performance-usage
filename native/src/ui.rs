use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
static BAR: AtomicIsize = AtomicIsize::new(0);
const RECHECK_COMPOSER: u32 = WM_APP + 3;
unsafe extern "system" fn on_focus(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let bar = BAR.load(Ordering::Relaxed);
    if event == EVENT_OBJECT_FOCUS && bar != 0 {
        PostMessageW(bar as HWND, RECHECK_COMPOSER, 0, 0);
    } else {
        changed(bar);
    }
}
use super::*;
use std::{
    cell::RefCell,
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::CreateMutexW},
    UI::Input::KeyboardAndMouse::*,
};

#[derive(Default, Clone)]
struct Display {
    s: Stats,
    dpi: u32,
    dark: bool,
    selected: i32,
    hover: i32,
    width: i32,
    height: i32,
    edges: [i32; 3],
    card: isize,
}
thread_local! {static DISPLAY:RefCell<Display>=RefCell::new(Display::default());}

impl Display {
    fn bar(&self) -> paint::Bar<'_> {
        paint::Bar {
            stats: &self.s,
            dpi: self.dpi,
            width: self.width,
            dark: self.dark,
            hover: self.hover,
            selected: self.selected,
        }
    }
}

unsafe fn render(hwnd: HWND, dc: HDC) {
    let d = DISPLAY.with(|v| v.borrow().clone());
    if d.dpi == 0 {
        return;
    }
    let card = d.card == hwnd as isize;
    if card && d.selected < 0 {
        return;
    }
    let (w, h) = if card {
        paint::detail_size(d.dpi, d.selected)
    } else {
        (d.width, d.height)
    };
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, h);
    if !mem.is_null() && !bmp.is_null() {
        let old = SelectObject(mem, bmp);
        if card {
            paint::detail(mem, &d.s, d.dpi, d.dark, d.selected);
        } else {
            d.bar().opaque(mem);
        }
        BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
    }
    DeleteObject(bmp);
    DeleteDC(mem);
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEMOVE => {
            if DISPLAY.with(|v| {
                let d = v.borrow();
                h as isize != d.card && hit(l as i16 as i32, &d) != d.hover
            }) {
                changed(h as isize);
            }
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_LAYERED == 0 {
                render(h, dc);
            }
            EndPaint(h, &ps);
            0
        }
        WM_PRINTCLIENT => {
            render(h, w as HDC);
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            PostMessageW(h, WM_APP + 2, m as usize, l);
            0
        }
        WM_DESTROY | WM_CLOSE => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

unsafe fn is_dark() -> bool {
    let mut light = 1u32;
    let mut n = 4;
    RegGetValueW(
        HKEY_CURRENT_USER,
        wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
        wide("AppsUseLightTheme").as_ptr(),
        RRF_RT_REG_DWORD,
        null_mut(),
        (&mut light as *mut u32).cast(),
        &mut n,
    );
    light == 0
}
unsafe fn rect(h: HWND) -> RECT {
    let mut r = zeroed();
    GetWindowRect(h, &mut r);
    r
}
unsafe fn work(h: HWND) -> RECT {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    mi.rcWork
}
unsafe fn position(h: HWND, x: i32, y: i32, w: i32, height: i32, dpi: u32, redraw: bool) {
    let r = rect(h);
    let resize = r.right - r.left != w || r.bottom - r.top != height;
    if resize || r.left != x || r.top != y || IsWindowVisible(h) == 0 {
        SetWindowPos(
            h,
            HWND_TOP,
            x,
            y,
            w,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
        );
        if resize {
            let rad = (14 * dpi / 96) as i32;
            let region = CreateRoundRectRgn(0, 0, w + 1, height + 1, rad, rad);
            if !region.is_null() && SetWindowRgn(h, region, 1) == 0 {
                DeleteObject(region);
            }
        }
    }
    if resize || redraw {
        InvalidateRect(h, null(), 0);
        UpdateWindow(h);
    }
}
fn hit(x: i32, d: &Display) -> i32 {
    if x < 0 || x >= d.width {
        return -1;
    }
    d.edges.iter().position(|e| x < *e).map_or(-1, |i| i as i32)
}

fn active_placement(
    anchor: Option<(Target, Placement, Instant)>,
    key: Target,
    r: RECT,
    dpi: u32,
    elapsed: Duration,
    floating: bool,
) -> Option<Placement> {
    let (target, placement, at) = anchor?;
    if target != key || at.elapsed() >= Duration::from_secs(6) {
        return None;
    }
    match placement {
        Placement::Anchored(s)
            if s.dpi == dpi
                && s.x >= r.left
                && s.x.saturating_add(s.width) <= r.right
                && s.y >= r.top
                && s.y < r.bottom =>
        {
            Some(placement)
        }
        Placement::Floating if floating || elapsed >= Duration::from_millis(1300) => {
            Some(placement)
        }
        _ => None,
    }
}

fn fit_slot(mut s: Slot, area: RECT, height: i32) -> Option<Slot> {
    let left = s.x.max(area.left);
    let end = s.x.checked_add(s.width)?.min(area.right);
    if s.dpi == 0
        || end.checked_sub(left)? < (72 * s.dpi as i32 + 48) / 96
        || s.y < area.top
        || s.y.checked_add(height)? > area.bottom
    {
        return None;
    }
    s.x = left;
    s.width = end - left;
    Some(s)
}

fn detail_top(y: i32, bh: i32, ch: i32, gap: i32, area: RECT) -> i32 {
    let above = y - ch - gap;
    if above >= area.top {
        above
    } else {
        (y + bh + gap).min(area.bottom - ch).max(area.top)
    }
}

// A right click only opens the menu. Cancellation, errors and dismissing the
// popup all keep the process alive. Only the explicit command can exit.
unsafe fn exit_menu(owner: HWND, coords: LPARAM, demo: bool) -> bool {
    const EXIT: i32 = 2;
    const FOLLOW: i32 = 3;
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return false;
    }
    let mut pt = POINT {
        x: coords as i16 as i32,
        y: (coords >> 16) as i16 as i32,
    };
    let mut choice = 0;
    let temporary = !demo && follow::temporary();
    let follow = if demo || temporary {
        Ok(false)
    } else {
        follow::configure(follow::Action::Status)
    };
    if !demo {
        let flags = if matches!(follow, Ok(true)) {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        };
        AppendMenuW(
            menu,
            MF_STRING | flags | if temporary { MF_GRAYED } else { 0 },
            FOLLOW as usize,
            wide(if temporary {
                "移出临时目录后可开启随启"
            } else {
                "随 Codex 启动"
            })
            .as_ptr(),
        );
    }
    if ClientToScreen(owner, &mut pt) != 0
        && AppendMenuW(menu, MF_STRING, 1, wide("取消").as_ptr()) != 0
        && AppendMenuW(menu, MF_STRING, EXIT as usize, wide("退出底栏").as_ptr()) != 0
    {
        let previous = GetForegroundWindow();
        // The menu needs keyboard focus for Esc. Never reactivate the host
        // when the user dismissed it by switching to another application.
        SetForegroundWindow(owner);
        choice = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTBUTTON,
            pt.x,
            pt.y - 4,
            owner,
            null(),
        );
        PostMessageW(owner, WM_NULL, 0, 0);
        if !previous.is_null() && GetForegroundWindow() == owner {
            SetForegroundWindow(previous);
        }
    }
    DestroyMenu(menu);
    if choice == FOLLOW && !demo {
        if let Err(reason) = follow.and_then(|on| follow::configure(follow::Action::Set(!on))) {
            report(&format!(
                "随启设置没有更改。{reason}\n仍可双击程序手动启动。"
            ));
        }
    }
    choice == EXIT
}

fn report(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("Codex · 性能与用量").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

const NO_HOST:&str="没有找到可见的 Codex 窗口。\n请打开或还原 Microsoft Store 版 Codex，进入本地聊天后再双击程序。";

// Manual re-launch is the help entry point, even if the bar itself is hidden.
fn diagnose() {
    let Some((hwnd, pid)) = host::find() else {
        report(NO_HOST);
        return;
    };
    let mut router = route::Route::new();
    let Some(id) = router.current(pid) else {
        report(if router.has_log() {
            "底栏已运行，但没有识别到当前本地聊天。\n请回到 Codex，打开已有对话。若仍不显示，切换一次聊天后再试。"
        } else {
            "底栏已运行，但找不到可读取的桌面日志。\n请确认正在使用 Microsoft Store 版 Codex，并重新打开一个本地聊天。"
        });
        return;
    };
    let Some(path) = route::resolve(&id) else {
        report("已识别聊天，但没有找到对应的本地记录。\n新聊天请先发出一条消息。若使用了自定义 CODEX_HOME，请确认目录设置正确。");
        return;
    };
    if data::Reader::open(&path, &id).is_err() {
        report(
            "已找到本地记录，但暂时无法读取或核对。\n请确认当前用户有读取权限，稍后重新打开聊天。",
        );
    } else {
        let slot = host::Locator::new().and_then(|mut worker| worker.locate(hwnd, false));
        report(match slot {
            Some(Placement::Anchored(s)) if s.width < (72 * s.dpi as i32 + 48)/96 =>
                "输入框下方没有足够空间，底栏已暂时隐藏。\n请加宽 Codex 窗口或收起侧栏。",
            None => "未找到可见的聊天输入框，底栏已暂时隐藏。\n请关闭图片预览或对话框，回到聊天页面后重试。",
            Some(Placement::Floating) => "输入框布局发生变化，请检查窗口下部的备用位置。",
            _ => "底栏已运行，当前聊天记录可读取。\n请切回 Codex 查看输入框下方。窗口较窄时只显示图标。",
        });
    }
}

fn wait_for_host(
    mut lookup: impl FnMut() -> Option<Target>,
    mut pause: impl FnMut(Duration),
) -> Option<Target> {
    let mut elapsed = 0;
    loop {
        if let Some(host) = lookup() {
            return Some(host);
        }
        if elapsed >= 45000 {
            return None;
        }
        let interval = if elapsed < 3000 { 150 } else { 500 };
        pause(Duration::from_millis(interval));
        elapsed += interval;
    }
}

pub fn run(cmd: &str) {
    unsafe {
        let demo = cmd == "--demo";
        let class = wide("CodexPerformanceUsage.Native.Alpha2");
        let title = wide(if demo {
            "Codex · 演示"
        } else {
            "Codex · 性能与用量"
        });
        if cmd == "--exit" {
            for s in ["Codex · 性能与用量", "Codex · 演示"] {
                let h = FindWindowW(class.as_ptr(), wide(s).as_ptr());
                if !h.is_null() {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
            }
            return;
        }
        let auto = cmd == "--follow";
        let lookup = || host::foreground().or_else(host::find);
        if auto && wait_for_host(lookup, thread::sleep).is_none() {
            return;
        }
        let mutex = CreateMutexW(
            null(),
            0,
            wide(if demo {
                r"Local\CPU2.Demo2"
            } else {
                r"Local\CPU2.Alpha2"
            })
            .as_ptr(),
        );
        if mutex.is_null() {
            if !auto {
                report("无法启动底栏，请检查当前 Windows 用户权限。");
            }
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            if cmd.is_empty() {
                diagnose();
            }
            return;
        }
        if cmd.is_empty() && !follow::temporary() {
            if let Err(reason) = follow::configure(follow::Action::FirstRun) {
                report(&format!(
                    "未能开启随 Codex 启动。{reason}\n仍可手动使用底栏。"
                ));
            }
        }
        let mut owner = if demo { None } else { lookup() };
        if !demo && owner.is_none() {
            if !auto {
                report(NO_HOST);
            }
            CloseHandle(mutex);
            return;
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }
        let create = |name: &[u16], owner: HWND| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | if owner.is_null() { WS_EX_LAYERED } else { 0 },
                class.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                instance,
                null(),
            )
        };
        let bar = create(&title, null_mut());
        let card = create(&wide("Codex · 详情"), bar);
        if bar.is_null() || card.is_null() {
            return;
        }
        let feed = Arc::new(Feed::default());
        let tx = (!demo).then(|| start_workers(bar as isize, feed.clone(), cmd == "--floating"));
        let mut d = Display {
            card: card as isize,
            hover: -1,
            selected: -1,
            dark: is_dark(),
            ..Default::default()
        };
        if let Some((h, _)) = owner {
            SetWindowLongPtrW(bar, GWLP_HWNDPARENT, h);
        }
        let mut active = None::<Target>;
        let mut id = None;
        let mut time = Instant::now();
        let mut start = Instant::now();
        let mut last_down = false;
        let mut visible = false;
        let mut layered = true;
        let mut last_rect = (0, 0, 0, 0);
        let floating = cmd == "--floating";
        let mut msg: MSG = zeroed();
        BAR.store(bar as isize, Ordering::Relaxed);
        let hook = if demo {
            null_mut()
        } else {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(on_focus),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        let mut focus_hook: HWINEVENTHOOK = null_mut();
        let mut interval = 300;
        SetTimer(bar, 1, interval, None);
        PostMessageW(bar, WM_APP + 1, 0, 0);
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == RECHECK_COMPOSER {
                if let (Some(k), Some(workers)) = (active, &tx) {
                    if GetForegroundWindow() as isize == k.0 {
                        let _ = workers.locate.send(LocateRequest::Focus);
                    }
                }
                continue;
            }
            if !matches!(msg.message, WM_TIMER | WM_APP..=0x8002) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            if msg.message == WM_APP + 2 && msg.wParam == WM_RBUTTONUP as usize {
                if exit_menu(msg.hwnd, msg.lParam, demo) {
                    break;
                }
                continue;
            }
            let key = if demo {
                None
            } else if let Some(k) = active {
                if GetForegroundWindow() as isize == k.0
                    && IsIconic(k.0 as HWND) == 0
                    && IsWindowVisible(k.0 as HWND) != 0
                {
                    Some(k)
                } else {
                    host::foreground()
                }
            } else {
                host::foreground()
            };
            let cadence = if d.selected >= 0 {
                45
            } else if d.hover >= 0 {
                100
            } else if key.is_none() && !demo && !hook.is_null() {
                1200
            } else {
                300
            };
            if cadence != interval {
                interval = cadence;
                SetTimer(bar, 1, interval, None);
            }
            let owner_changed = key.is_some() && key != owner;
            if let Some(k) = key {
                if owner != Some(k) {
                    owner = Some(k);
                    SetWindowLongPtrW(bar, GWLP_HWNDPARENT, k.0);
                }
            } else if let Some((h, pid)) = owner {
                let mut now = 0;
                GetWindowThreadProcessId(h as HWND, &mut now);
                if now != pid {
                    if let Some(other) = host::find() {
                        SetWindowLongPtrW(bar, GWLP_HWNDPARENT, other.0);
                        owner = Some(other);
                    } else {
                        break;
                    }
                }
            }
            if key != active {
                // In-document dialogs don't trigger EVENT_SYSTEM_FOREGROUND.
                // Watch only the active Codex process, never the whole desktop.
                if !focus_hook.is_null() {
                    UnhookWinEvent(focus_hook);
                    focus_hook = null_mut();
                }
                if let Some((_, pid)) = key {
                    focus_hook = SetWinEventHook(
                        EVENT_OBJECT_FOCUS,
                        EVENT_OBJECT_FOCUS,
                        null_mut(),
                        Some(on_focus),
                        pid,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                }
                active = key;
                id = None;
                d.hover = -1;
                last_rect = (0, 0, 0, 0);
                start = Instant::now();
                d.selected = -1;
                *feed.view.lock().unwrap() = Frame::default();
                *feed.live.lock().unwrap() = None;
                *feed.anchor.lock().unwrap() = None;
                if let Some(tx) = &tx {
                    let _ = tx.target.send(key);
                }
            }
            let mut dirty = !visible || owner_changed;
            let mut data_changed = false;
            let h = key.map_or(null_mut(), |k| k.0 as HWND);
            let mut slot = None;
            let mut ready = demo;
            if let Some(k) = key {
                let r = rect(h);
                let coords = (r.left, r.top, r.right, r.bottom);
                let moving = coords != last_rect;
                if moving {
                    if last_rect != (0, 0, 0, 0) {
                        start = Instant::now();
                        *feed.anchor.lock().unwrap() = None;
                        let _ = tx.as_ref().unwrap().target.send(key);
                    }
                    last_rect = coords;
                }
                let mut view = feed.view.lock().unwrap().clone();
                if view.stats.busy {
                    if let Some((target, name, rate, at)) = feed.live.lock().unwrap().as_ref() {
                        if *target == k
                            && Some(name) == view.id.as_ref()
                            && at.elapsed() < Duration::from_millis(1400)
                        {
                            view.stats.live = Some(*rate)
                        }
                    }
                }
                if id != view.id {
                    id = view.id;
                    d.selected = -1;
                    dirty = true;
                }
                if d.s != view.stats {
                    dirty |= d.dpi == 0 || paint::bar_changed(&d.s, &view.stats, d.dpi, d.width);
                    d.s = view.stats;
                    data_changed = true;
                }
                ready = view.target == k && id.is_some() && IsIconic(h) == 0;
                let anchor = *feed.anchor.lock().unwrap();
                match active_placement(anchor, k, r, GetDpiForWindow(h), start.elapsed(), floating)
                {
                    Some(Placement::Anchored(s)) => slot = Some(s),
                    Some(Placement::Floating) => {}
                    None => ready = false,
                }
            } else if demo && !visible {
                d.s = sample();
            }
            if !ready {
                if visible {
                    ShowWindow(card, SW_HIDE);
                    ShowWindow(bar, SW_HIDE);
                    d.selected = -1;
                    d.hover = -1;
                    visible = false;
                }
                continue;
            }
            if time.elapsed() > Duration::from_secs(3) {
                let theme = is_dark();
                dirty |= d.dark != theme;
                d.dark = theme;
                time = Instant::now();
            }
            let mut area = work(h);
            let dpi = if demo {
                GetDpiForSystem()
            } else {
                GetDpiForWindow(h)
            }
            .max(96);
            let scale = |n: i32| (n * dpi as i32 + 48) / 96;
            let candidate = slot.unwrap_or_else(|| {
                let r = if demo { area } else { rect(h) };
                let width = (r.right - r.left - 16).min(scale(490)).max(0);
                Slot {
                    x: r.left + (r.right - r.left - width) / 2,
                    y: (r.bottom - scale(if demo { 130 } else { 104 }))
                        .min(area.bottom - scale(32)),
                    width: if r.bottom - r.top < scale(132) {
                        0
                    } else {
                        width
                    },
                    dpi,
                }
            });
            if slot.is_some() {
                let mut mi: MONITORINFO = zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                let center = POINT {
                    x: candidate.x.saturating_add(candidate.width / 2),
                    y: candidate.y,
                };
                if GetMonitorInfoW(MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST), &mut mi) != 0
                {
                    area = mi.rcWork;
                }
            }
            let Some(s) = fit_slot(candidate, area, scale(26)) else {
                if visible {
                    ShowWindow(card, SW_HIDE);
                    ShowWindow(bar, SW_HIDE);
                    visible = false;
                    d.selected = -1;
                    d.hover = -1;
                }
                continue;
            };
            let (w, bh, edges) = paint::size(&d.s, dpi, s.width);
            dirty |= d.width != w || d.dpi != dpi || d.edges != edges;
            d.width = w;
            d.height = bh;
            d.dpi = dpi;
            d.edges = edges;
            let x = s.x + (s.width - w) / 2;
            let y = s.y;
            let mut point = zeroed();
            GetCursorPos(&mut point);
            let hover = if point.y >= y && point.y < y + bh {
                hit(point.x - x, &d)
            } else {
                -1
            };
            dirty |= hover != d.hover;
            d.hover = hover;
            let down = d.selected >= 0 && GetAsyncKeyState(VK_LBUTTON as i32) < 0;
            if d.selected >= 0 && down && !last_down && hover < 0 && WindowFromPoint(point) != card
            {
                d.selected = -1;
                dirty = true;
            }
            last_down = down;
            if msg.message == WM_APP + 2 {
                let col = if msg.hwnd == bar {
                    hit(msg.lParam as i16 as i32, &d)
                } else {
                    -1
                };
                d.selected = if col == d.selected { -1 } else { col };
                dirty = true;
            }
            if dirty || data_changed && d.selected >= 0 {
                DISPLAY.with(|v| *v.borrow_mut() = d.clone());
            }
            if layered && dirty {
                if layer::Layer::render(&d.bar()).is_some_and(|frame| frame.present(bar, x, y)) {
                    if !visible || owner_changed {
                        // UpdateLayeredWindow sets bounds but leaves z-order unchanged.
                        // A foreground owner can otherwise cover the first frame.
                        SetWindowPos(
                            bar,
                            HWND_TOP,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOACTIVATE
                                | SWP_SHOWWINDOW
                                | SWP_NOOWNERZORDER,
                        );
                    }
                } else {
                    // Preserve a readable, clickable fallback on unsupported displays.
                    layered = false;
                    SetWindowLongW(
                        bar,
                        GWL_EXSTYLE,
                        GetWindowLongW(bar, GWL_EXSTYLE) & !(WS_EX_LAYERED as i32),
                    );
                }
            }
            if !layered || !dirty {
                position(bar, x, y, w, bh, dpi, dirty);
            }
            visible = true;
            if d.selected >= 0 {
                let (cw, ch) = paint::detail_size(dpi, d.selected);
                let idx = d.selected as usize;
                let center = (if idx == 0 { 0 } else { d.edges[idx - 1] } + d.edges[idx]) / 2;
                let left = (x + center - cw / 2).clamp(area.left, (area.right - cw).max(area.left));
                let top = detail_top(y, bh, ch, scale(6), area);
                position(card, left, top, cw, ch, dpi, dirty || data_changed);
            } else if IsWindowVisible(card) != 0 {
                ShowWindow(card, SW_HIDE);
            }
        }
        BAR.store(0, Ordering::Relaxed);
        if !focus_hook.is_null() {
            UnhookWinEvent(focus_hook);
        }
        if !hook.is_null() {
            UnhookWinEvent(hook);
        }
        DestroyWindow(card);
        DestroyWindow(bar);
        CloseHandle(mutex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_timeout_never_revives_or_moves_bar() {
        let key = (123, 45);
        let r = RECT {
            left: 98,
            top: 60,
            right: 1848,
            bottom: 985,
        };
        let original = Placement::Anchored(Slot {
            x: 820,
            y: 922,
            width: 474,
            dpi: 120,
        });
        let now = Instant::now();
        let resolve =
            |anchor, ms| active_placement(anchor, key, r, 120, Duration::from_millis(ms), false);
        assert_eq!(resolve(Some((key, original, now)), 0), Some(original));
        for ms in [0, 1300, 1800, 6000, 120000] {
            assert_eq!(resolve(None, ms), None);
        }
        assert_eq!(resolve(Some(((42, 45), original, now)), 2000), None);
        assert_eq!(
            resolve(Some((key, original, now - Duration::from_secs(7))), 9000),
            None
        );
        assert_eq!(resolve(Some((key, original, now)), 120001), Some(original));
        assert_eq!(resolve(Some((key, Placement::Floating, now)), 500), None);
        assert_eq!(
            resolve(Some((key, Placement::Floating, now)), 1400),
            Some(Placement::Floating)
        );
    }
    #[test]
    fn follow_checks_immediately_and_stops_at_deadline() {
        let target = Some((123, 45));
        assert_eq!(
            wait_for_host(|| target, |_| panic!("ready host must not sleep")),
            target
        );
        let mut polls = 0;
        let mut total = Duration::ZERO;
        assert_eq!(
            wait_for_host(
                || {
                    polls += 1;
                    if polls == 6 {
                        target
                    } else {
                        None
                    }
                },
                |d| total += d
            ),
            target
        );
        assert_eq!(total, Duration::from_millis(750));
        total = Duration::ZERO;
        assert_eq!(wait_for_host(|| None, |d| total += d), None);
        assert_eq!(total, Duration::from_secs(45));
    }

    #[test]
    fn window_edges_on_secondary_monitor() {
        let area = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 920,
        };
        let slot = Slot {
            x: -1960,
            y: 880,
            width: 250,
            dpi: 120,
        };
        let fitted = fit_slot(slot, area, 33).unwrap();
        for dpi in [96, 120, 144, 192] {
            assert!(fit_slot(
                Slot {
                    width: 0,
                    dpi,
                    ..slot
                },
                area,
                33
            )
            .is_none());
            let clipped = fit_slot(
                Slot {
                    x: -360,
                    width: 500,
                    dpi,
                    ..slot
                },
                area,
                33,
            )
            .unwrap();
            assert_eq!(clipped.x + clipped.width, area.right);
        }
        assert_eq!((fitted.x, fitted.width), (-1920, 210));
        assert!(fit_slot(Slot { x: -40, ..slot }, area, 33).is_none());
        assert!(fit_slot(Slot { y: 900, ..slot }, area, 33).is_none());
        assert_eq!(detail_top(880, 33, 395, 8, area), 477);
        assert_eq!(detail_top(-110, 33, 395, 8, area), -69);
        let small = RECT {
            bottom: 320,
            ..area
        };
        assert_eq!(detail_top(12, 33, 395, 8, small), -75);
    }
}
