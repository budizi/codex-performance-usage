use crate::model::Slot;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;

use windows::core::VARIANT;
use windows::Win32::Foundation::{HWND, RECT as UiaRect};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    AutomationElementMode_None, CUIAutomation, IUIAutomation, IUIAutomationCacheRequest,
    IUIAutomationCondition, IUIAutomationElement, IUIAutomationTreeWalker, TreeScope_Descendants,
    UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId,
};

use windows_sys::Win32::Foundation::{CloseHandle, POINT, RECT as SysRect};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible,
};

// UIA control type ids are language independent (Chinese and English UIs use the same values).
const CONTROL_EDIT: i32 = 50004;
const CONTROL_TOOLS: [i32; 4] = [50000, 50006, 50003, 50002]; // Button, Image, ComboBox, CheckBox
const BAR_HEIGHT_DIP: f64 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    Anchored(Slot),
    Floating,
}

fn is_dialog(class: &str) -> bool {
    class
        .split_ascii_whitespace()
        .any(|token| token == "codex-dialog")
}

// A missing editor is normal while a preview owns the document. Never infer
// permission to float from the time since the last successful location.
fn placement(
    dialog: bool,
    floating: bool,
    slot: Option<Slot>,
    unknown_layout: bool,
) -> Option<Placement> {
    if dialog {
        None
    } else if floating {
        Some(Placement::Floating)
    } else {
        slot.map(Placement::Anchored)
            .or(unknown_layout.then_some(Placement::Floating))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScreenPoint {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RectF {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl RectF {
    fn new(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    fn from_uia(r: UiaRect) -> Self {
        Self::new(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64)
    }

    fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    fn width(&self) -> f64 {
        self.right - self.left
    }

    fn height(&self) -> f64 {
        self.bottom - self.top
    }

    fn center_y(&self) -> f64 {
        self.top + self.height() / 2.0
    }

    fn offset(&self, dx: f64, dy: f64) -> Self {
        Self::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }
}

fn rect_is_empty(r: UiaRect) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

// Client-relative usable horizontal span and vertical centre, all in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    left: i32,
    right: i32,
    center: i32,
}

// Pure geometry, kept separate from COM/UIA so it can be tested without a desktop.
fn locate_geometry(
    bounds: RectF,
    controls: &[RectF],
    scale: f64,
    client_width: i32,
    client_height: i32,
) -> Option<Anchor> {
    if !scale.is_finite() || scale <= 0.0 || client_width <= 0 || client_height <= 0 {
        return None;
    }
    if bounds.is_empty() {
        return None;
    }
    let width = bounds.width();
    if width < 160.0 * scale
        || bounds.bottom > client_height as f64 + 4.0
        || bounds.left < 0.0
        || bounds.right > client_width as f64 + 5.0
    {
        return None;
    }

    let mut buttons: Vec<&RectF> = controls
        .iter()
        .filter(|r| {
            !r.is_empty()
                && r.width() >= 15.0 * scale
                && r.height() >= 18.0 * scale
                && r.height() < 45.0 * scale
                && r.bottom <= bounds.bottom + 3.0
                && r.bottom > bounds.bottom - 22.0 * scale
                && r.left >= bounds.left - 1.0
                && r.right <= bounds.right + 1.0
        })
        .collect();
    if buttons.len() < 2 {
        return None;
    }
    buttons.sort_by(|a, b| a.left.total_cmp(&b.left));
    let last = buttons[buttons.len() - 1];
    let center_y = last.top + last.height() / 2.0;

    let mut row: Vec<&RectF> = controls
        .iter()
        .filter(|r| {
            !r.is_empty()
                && r.width() > 5.0 * scale
                && r.height() > 5.0 * scale
                && (r.center_y() - center_y).abs() < 6.0 * scale
                && r.left >= bounds.left - 1.0
                && r.right <= bounds.right + 1.0
        })
        .collect();
    row.sort_by(|a, b| a.left.total_cmp(&b.left));

    let mut end = bounds.left + 10.0 * scale;
    let mut best = 0.0;
    let mut gap_left = 0.0;
    let mut gap_right = 0.0;
    let threshold = bounds.left + width * 0.4;
    for r in row {
        if r.left - end > best && r.left > threshold {
            best = r.left - end;
            gap_left = end;
            gap_right = r.left;
        }
        if r.right > end {
            end = r.right;
        }
    }
    if best < 50.0 * scale {
        return None;
    }

    let left = (gap_left + 9.0 * scale).ceil();
    let right = (gap_right - 6.0 * scale).floor();
    let center = center_y.round();
    if !left.is_finite()
        || !right.is_finite()
        || !center.is_finite()
        || left < i32::MIN as f64
        || right > i32::MAX as f64
        || center < i32::MIN as f64
        || center > i32::MAX as f64
    {
        return None;
    }
    let (left, right, center) = (left as i32, right as i32, center as i32);
    if right <= left {
        return None;
    }
    Some(Anchor {
        left,
        right,
        center,
    })
}

// Converts a client-relative anchor to physical screen coordinates. The usable area is a
// 26dip-high bar vertically centred on the composer tool row.
fn anchor_to_slot(origin_x: i32, origin_y: i32, anchor: Anchor, dpi: u32) -> Option<Slot> {
    if dpi == 0 {
        return None;
    }
    let width = anchor.right.checked_sub(anchor.left)?;
    if width < (dpi as i32 * 54 / 96) {
        return None;
    }
    let scale = dpi as f64 / 96.0;
    let half = (BAR_HEIGHT_DIP * scale / 2.0).round();
    if !half.is_finite() || half < 0.0 || half > i32::MAX as f64 {
        return None;
    }
    let x = origin_x.checked_add(anchor.left)?;
    let y = origin_y.checked_add(anchor.center.checked_sub(half as i32)?)?;
    Some(Slot { x, y, width, dpi })
}

fn is_host_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case("ChatGPT.exe") || name.eq_ignore_ascii_case("Codex.exe")
}

// Mirrors legacy host validation: the executable must live under an OpenAI.Codex_* package
// directory or a component named Codex, so unrelated programs with the same process name fail.
fn is_host_path(path: &str) -> bool {
    path.split(['\\', '/']).any(|part| {
        part.eq_ignore_ascii_case("Codex")
            || matches!(part.get(..13), Some(prefix) if prefix.eq_ignore_ascii_case("OpenAI.Codex_"))
    })
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle as isize == 0 {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        let _ = CloseHandle(handle);
        if ok == 0 || len == 0 || len as usize > buf.len() {
            return None;
        }
        let path = &buf[..len as usize];
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        if end == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&path[..end]))
    }
}

/// Returns the foreground window handle and PID when it is the Codex/ChatGPT host main window.
pub fn foreground() -> Option<(isize, u32)> {
    inspect(unsafe { GetForegroundWindow() })
}
pub fn find() -> Option<(isize, u32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;
    unsafe extern "system" fn each(hwnd: windows_sys::Win32::Foundation::HWND, data: isize) -> i32 {
        if let Some(k) = inspect(hwnd) {
            *(data as *mut Option<(isize, u32)>) = Some(k);
            return 0;
        }
        1
    }
    let mut found: Option<(isize, u32)> = None;
    unsafe {
        EnumWindows(
            Some(each),
            (&mut found as *mut Option<(isize, u32)>) as isize,
        );
    }
    found
}
fn inspect(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<(isize, u32)> {
    unsafe {
        if hwnd as isize == 0 {
            return None;
        }
        let mut class_buf = [0u16; 128];
        let n = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if n <= 0 {
            return None;
        }
        let class = String::from_utf16_lossy(&class_buf[..n as usize]);
        if !class.starts_with("Chrome_WidgetWin_") {
            return None;
        }
        if IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let mut pid = 0u32;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == 0 {
            return None;
        }
        let path = process_path(pid)?;
        let exe = path.rsplit(['\\', '/']).next().unwrap_or("");
        if !is_host_exe(exe) || !is_host_path(&path) {
            return None;
        }
        Some((hwnd as isize, pid))
    }
}

fn client_metrics(hwnd: isize) -> Option<(i32, i32, ScreenPoint)> {
    unsafe {
        let h = hwnd as _;
        let mut rect = SysRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(h, &mut rect) == 0 || rect.right <= 0 || rect.bottom <= 0 {
            return None;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(h, &mut origin) == 0 {
            return None;
        }
        Some((
            rect.right,
            rect.bottom,
            ScreenPoint {
                x: origin.x,
                y: origin.y,
            },
        ))
    }
}

// The caller owns the dedicated UIA thread. Release COM references before CoUninitialize.
pub struct Locator(Option<Worker>);
impl Locator {
    pub fn new() -> Option<Self> {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        }
        let result = Self(Worker::create());
        result.0.as_ref()?;
        Some(result)
    }
    pub fn reply(&mut self, hwnd: isize, reset: bool) -> Option<String> {
        let worker = self.0.as_mut()?;
        if reset {
            worker.turn = None
        }
        let value = worker.reply(hwnd);
        if value.is_none() {
            worker.turn = None
        }
        value
    }
    pub fn locate(&mut self, hwnd: isize, floating: bool) -> Option<Placement> {
        let worker = self.0.as_mut()?;
        let dialog = worker.dialog_open(hwnd);
        worker.unknown_layout = false;
        let slot = if floating || dialog {
            None
        } else {
            worker.locate(hwnd)
        };
        // A detached composer may still report its last nonempty bounds.
        if slot.is_none() {
            worker.body = None;
        }
        placement(dialog, floating, slot, worker.unknown_layout)
    }
}
impl Drop for Locator {
    fn drop(&mut self) {
        drop(self.0.take());
        unsafe { CoUninitialize() };
    }
}
struct Worker {
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    edit_condition: IUIAutomationCondition,
    tool_condition: IUIAutomationCondition,
    tool_cache: IUIAutomationCacheRequest,
    body: Option<IUIAutomationElement>,
    body_hwnd: isize,
    dialog: Option<(isize, IUIAutomationElement)>,
    unknown_layout: bool,
    turn: Option<IUIAutomationElement>,
}

impl Worker {
    fn create() -> Option<Self> {
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let walker = unsafe { automation.RawViewWalker() }.ok()?;
        let edit_condition = control_condition(&automation, CONTROL_EDIT)?;
        let mut tool_conditions = Vec::with_capacity(CONTROL_TOOLS.len());
        for control_type in CONTROL_TOOLS {
            tool_conditions.push(control_condition(&automation, control_type)?);
        }
        let mut tool_condition = tool_conditions.pop()?;
        for cond in tool_conditions {
            tool_condition =
                unsafe { automation.CreateOrCondition(&tool_condition, &cond) }.ok()?;
        }
        let tool_cache = unsafe { automation.CreateCacheRequest() }.ok()?;
        unsafe { tool_cache.AddProperty(UIA_BoundingRectanglePropertyId) }.ok()?;
        unsafe { tool_cache.SetAutomationElementMode(AutomationElementMode_None) }.ok()?;
        Some(Self {
            automation,
            walker,
            edit_condition,
            tool_condition,
            tool_cache,
            body: None,
            body_hwnd: 0,
            dialog: None,
            unknown_layout: false,
            turn: None,
        })
    }

    fn dialog_open(&mut self, hwnd: isize) -> bool {
        // The preview is inside the same Chrome_WidgetWin_1. Keep checking the
        // dialog itself when focus moves from the image to a toolbar button.
        unsafe {
            if self.dialog.as_ref().is_some_and(|(owner, el)| {
                *owner == hwnd
                    && el.CurrentIsOffscreen().is_ok_and(|off| !off.as_bool())
                    && el
                        .CurrentBoundingRectangle()
                        .is_ok_and(|r| !rect_is_empty(r))
            }) {
                return true;
            }
            self.dialog = None;
            let Ok(el) = self.automation.GetFocusedElement() else {
                return false;
            };
            if GetForegroundWindow() as isize == hwnd
                && el
                    .CurrentClassName()
                    .is_ok_and(|name| is_dialog(&name.to_string()))
            {
                self.dialog = Some((hwnd, el));
                return true;
            }
        }
        false
    }

    fn locate(&mut self, hwnd: isize) -> Option<Slot> {
        let h = hwnd as _;
        if unsafe { IsIconic(h) } != 0 {
            return None;
        }
        let dpi = unsafe { GetDpiForWindow(h) };
        if dpi == 0 {
            return None;
        }
        let (client_width, client_height, origin) = client_metrics(hwnd)?;

        let body = self.body_for(hwnd)?;
        let bounds_rect = unsafe { body.CurrentBoundingRectangle() }.ok()?;
        if rect_is_empty(bounds_rect) {
            self.body = None;
            return None;
        }
        let controls = self.tool_rects(&body, origin.x, origin.y)?;

        // Reject if the window changed DPI, moved to another monitor, or resized during UIA calls.
        if unsafe { IsIconic(h) } != 0 {
            return None;
        }
        if unsafe { GetDpiForWindow(h) } != dpi {
            return None;
        }
        let (cw2, ch2, origin2) = client_metrics(hwnd)?;
        if cw2 != client_width
            || ch2 != client_height
            || origin2.x != origin.x
            || origin2.y != origin.y
        {
            return None;
        }

        let scale = dpi as f64 / 96.0;
        let bounds = RectF::from_uia(bounds_rect).offset(-(origin.x as f64), -(origin.y as f64));
        let Some(slot) = locate_geometry(bounds, &controls, scale, client_width, client_height)
            .and_then(|anchor| anchor_to_slot(origin.x, origin.y, anchor, dpi))
        else {
            // A known composer with no gap must not be covered by the
            // floating fallback. A zero-width slot makes fit_slot hide it.
            self.body = None;
            return (controls.len() >= 2).then_some(Slot {
                x: origin.x,
                y: origin.y,
                width: 0,
                dpi,
            });
        };
        Some(slot)
    }

    fn reply(&mut self, hwnd: isize) -> Option<String> {
        use windows::Win32::UI::Accessibility::{UIA_ClassNamePropertyId, UIA_NamePropertyId};
        let text = control_condition(&self.automation, 50020)?;
        let is_agent = |m: &IUIAutomationElement| {
            unsafe { m.CurrentName() }.is_ok_and(|name| {
                matches!(
                    name.to_string().trim(),
                    "ChatGPT 说："
                        | "Codex 说："
                        | "ChatGPT said:"
                        | "Codex said:"
                        | "ChatGPT said"
                        | "Codex said"
                )
            })
        };
        unsafe {
            if self.turn.is_none() {
                let root = self.automation.ElementFromHandle(HWND(hwnd as _)).ok()?;
                let cache = self.automation.CreateCacheRequest().ok()?;
                cache.AddProperty(UIA_ClassNamePropertyId).ok()?;
                let elems = root
                    .FindAllBuildCache(TreeScope_Descendants, &text, &cache)
                    .ok()?;
                let n = elems.Length().ok()?;
                for idx in ((n - 160).max(0)..n).rev() {
                    let el = elems.GetElement(idx).ok()?;
                    if !el
                        .CachedClassName()
                        .ok()?
                        .to_string()
                        .starts_with("sr-only")
                    {
                        continue;
                    }
                    if is_agent(&el) {
                        self.turn = self.walker.GetParentElement(&el).ok();
                        break;
                    }
                    if matches!(
                        el.CurrentName().ok()?.to_string().trim(),
                        "你说：" | "You said:" | "You said"
                    ) {
                        return None;
                    }
                }
            }
            let last = self.walker.GetLastChildElement(self.turn.as_ref()?).ok()?;
            let class = last.CurrentClassName().ok()?.to_string();
            // This is the turn which is still running tools. Reuse its root
            // instead of rebuilding the whole accessibility tree on a timer.
            if class.contains("group/activity-header") || class == "outline-none" {
                return Some(String::new());
            }
            if !class.starts_with("Paragraph-") {
                return None;
            }
            if last.CurrentIsOffscreen().ok()?.as_bool() {
                return Some(String::new());
            }
            let marker = self.walker.GetPreviousSiblingElement(&last).ok()?;
            if !marker
                .CurrentClassName()
                .ok()?
                .to_string()
                .starts_with("sr-only")
                || !is_agent(&marker)
            {
                return None;
            }
            let cache = self.automation.CreateCacheRequest().ok()?;
            cache.AddProperty(UIA_NamePropertyId).ok()?;
            cache
                .SetAutomationElementMode(AutomationElementMode_None)
                .ok()?;
            let parts = last
                .FindAllBuildCache(TreeScope_Descendants, &text, &cache)
                .ok()?;
            let mut body = String::new();
            for i in 0..parts.Length().ok()?.min(160) {
                body.push_str(&parts.GetElement(i).ok()?.CachedName().ok()?.to_string());
                if body.len() > 48000 {
                    return None;
                }
            }
            Some(body)
        }
    }
    fn body_for(&mut self, hwnd: isize) -> Option<IUIAutomationElement> {
        if self.body_hwnd == hwnd {
            if let Some(body) = self.body.as_ref() {
                let rect_ok = unsafe { body.CurrentBoundingRectangle() }
                    .ok()
                    .map(|r| !rect_is_empty(r))
                    .unwrap_or(false);
                let onscreen = unsafe { body.CurrentIsOffscreen() }
                    .ok()
                    .map(|b| b.0 == 0)
                    .unwrap_or(false);
                if rect_ok && onscreen {
                    return Some(body.clone());
                }
            }
        }
        self.body = None;
        let body = self.find_body(hwnd)?;
        let onscreen = unsafe { body.CurrentIsOffscreen() }
            .ok()
            .map(|b| b.0 == 0)
            .unwrap_or(false);
        let rect_ok = unsafe { body.CurrentBoundingRectangle() }
            .ok()
            .map(|r| !rect_is_empty(r))
            .unwrap_or(false);
        if !onscreen || !rect_ok {
            return None;
        }
        self.body = Some(body.clone());
        self.body_hwnd = hwnd;
        Some(body)
    }

    fn find_body(&mut self, hwnd: isize) -> Option<IUIAutomationElement> {
        let root = unsafe { self.automation.ElementFromHandle(HWND(hwnd as _)) }.ok()?;
        let edits = unsafe { root.FindAll(TreeScope_Descendants, &self.edit_condition) }.ok()?;
        let len = unsafe { edits.Length() }.ok()?;
        for i in (0..len).rev() {
            let Ok(edit) = (unsafe { edits.GetElement(i) }) else {
                continue;
            };
            let Ok(class) = (unsafe { edit.CurrentClassName() }) else {
                continue;
            };
            if !class.to_string().starts_with("ProseMirror") {
                continue;
            }
            let offscreen = unsafe { edit.CurrentIsOffscreen() }
                .ok()
                .map(|b| b.0 != 0)
                .unwrap_or(true);
            if offscreen {
                continue;
            }
            let visible_editor =
                unsafe { edit.CurrentBoundingRectangle() }.is_ok_and(|r| !rect_is_empty(r));
            if !visible_editor {
                continue;
            }
            let mut current = edit;
            let mut ancestors = Vec::new();
            for _ in 0..8 {
                let Ok(parent) = (unsafe { self.walker.GetParentElement(&current) }) else {
                    break;
                };
                let Ok(parent_class) = (unsafe { parent.CurrentClassName() }) else {
                    break;
                };
                if parent_class.to_string().contains("ComposerLayoutBody") {
                    return Some(parent);
                }
                ancestors.push(parent.clone());
                current = parent;
            }
            // If the CSS class changes, accept only a compact ancestor of
            // the visible editor with a verifiable toolbar gap near the bottom.
            let (w, h, origin) = client_metrics(hwnd)?;
            let scale = unsafe { GetDpiForWindow(hwnd as _) } as f64 / 96.;
            for parent in ancestors {
                let Ok(r) = (unsafe { parent.CurrentBoundingRectangle() }) else {
                    continue;
                };
                let rect = RectF::from_uia(r).offset(-f64::from(origin.x), -f64::from(origin.y));
                if rect.height() < 52. * scale
                    || rect.height() > h as f64 * 0.65
                    || rect.bottom < h as f64 - 180. * scale
                {
                    continue;
                }
                let Some(controls) = self.tool_rects(&parent, origin.x, origin.y) else {
                    continue;
                };
                if locate_geometry(rect, &controls, scale, w, h).is_some() {
                    return Some(parent);
                }
            }
            // Preserve automatic fallback only for a visible editor whose
            // layout has actually changed, never for a detached editor.
            self.unknown_layout = true;
        }
        None
    }

    fn tool_rects(
        &self,
        body: &IUIAutomationElement,
        origin_x: i32,
        origin_y: i32,
    ) -> Option<Vec<RectF>> {
        let mut rects = Vec::new();
        {
            let condition = &self.tool_condition;
            let found = unsafe {
                body.FindAllBuildCache(TreeScope_Descendants, condition, &self.tool_cache)
            }
            .ok()?;
            let len = unsafe { found.Length() }.ok()?;
            for i in 0..len {
                let item = unsafe { found.GetElement(i) }.ok()?;
                let rect = unsafe { item.CachedBoundingRectangle() }.ok()?;
                if !rect_is_empty(rect) {
                    rects
                        .push(RectF::from_uia(rect).offset(-(origin_x as f64), -(origin_y as f64)));
                }
            }
        }
        Some(rects)
    }
}

fn control_condition(
    automation: &IUIAutomation,
    control_type: i32,
) -> Option<IUIAutomationCondition> {
    let value = VARIANT::from(control_type);
    unsafe { automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &value) }.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_hides_cached_toolbar_and_floating_modes() {
        assert!(is_dialog("codex-dialog z-50 outline-none"));
        assert!(is_dialog("fixed codex-dialog"));
        assert!(!is_dialog("Popover-Tdjgqb text-sm"));
        assert!(!is_dialog("codex-dialog-trigger"));
        let slot = Slot {
            x: 820,
            y: 922,
            width: 474,
            dpi: 120,
        };
        assert_eq!(placement(true, false, Some(slot), true), None);
        assert_eq!(placement(true, true, None, false), None);
        assert_eq!(placement(false, false, None, false), None);
        assert_eq!(
            placement(false, false, Some(slot), false),
            Some(Placement::Anchored(slot))
        );
    }

    #[test]
    fn fallback_needs_visible_unknown_layout_or_explicit_floating_mode() {
        assert_eq!(
            placement(false, false, None, true),
            Some(Placement::Floating)
        );
        assert_eq!(
            placement(false, true, None, false),
            Some(Placement::Floating)
        );
        let narrow = Slot {
            width: 0,
            ..Slot::default()
        };
        assert_eq!(
            placement(false, false, Some(narrow), true),
            Some(Placement::Anchored(narrow))
        );
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> RectF {
        RectF::new(x, y, x + w, y + h)
    }

    fn legacy_controls() -> Vec<RectF> {
        vec![
            r(735.0, 1020.0, 36.0, 35.0),
            r(770.0, 1020.0, 88.0, 35.0),
            r(1380.0, 1027.0, 21.0, 21.0),
            r(1405.0, 1020.0, 141.0, 35.0),
            r(1555.0, 1020.0, 36.0, 35.0),
            r(1600.0, 1020.0, 36.0, 35.0),
        ]
    }

    #[test]
    fn geometry_avoids_buttons_at_125_percent() {
        let bounds = r(725.0, 942.0, 921.0, 123.0);
        let a = locate_geometry(bounds, &legacy_controls(), 1.25, 1920, 1084).unwrap();
        assert_eq!((a.left, a.right, a.center), (870, 1372, 1038));
    }

    #[test]
    fn geometry_at_150_percent() {
        let bounds = r(0.0, 0.0, 900.0, 90.0);
        let controls = [r(12.0, 35.0, 90.0, 42.0), r(824.0, 35.0, 54.0, 42.0)];
        let a = locate_geometry(bounds, &controls, 1.5, 960, 600).unwrap();
        assert_eq!((a.left, a.right, a.center), (116, 815, 56));
    }

    #[test]
    fn geometry_multiline_keeps_vertical_center() {
        let bounds = r(725.0, 780.0, 921.0, 285.0);
        let a = locate_geometry(bounds, &legacy_controls(), 1.25, 1920, 1084).unwrap();
        assert_eq!((a.left, a.right, a.center), (870, 1372, 1038));
    }

    #[test]
    fn geometry_rejects_missing_or_narrow_controls() {
        let bounds = r(725.0, 942.0, 921.0, 123.0);
        assert!(locate_geometry(bounds, &[], 1.25, 1920, 1084).is_none());
        let narrow_bounds = r(0.0, 0.0, 205.0, 55.0);
        let controls = [r(10.0, 10.0, 90.0, 35.0), r(122.0, 10.0, 58.0, 35.0)];
        assert!(locate_geometry(narrow_bounds, &controls, 1.0, 220, 100).is_none());
    }

    #[test]
    fn geometry_rejects_invalid_bounds_and_scale() {
        let controls = legacy_controls();
        let ok = r(725.0, 942.0, 921.0, 123.0);
        assert!(locate_geometry(ok, &controls, 1.25, 1920, 1084).is_some());
        assert!(locate_geometry(r(0.0, 0.0, 0.0, 0.0), &controls, 1.25, 1920, 1084).is_none());
        assert!(locate_geometry(r(0.0, 0.0, 199.0, 90.0), &controls, 1.25, 1920, 1084).is_none());
        assert!(locate_geometry(r(0.0, 0.0, 900.0, 90.0), &controls, 1.5, 960, 85).is_none());
        assert!(locate_geometry(r(0.0, 0.0, 900.0, 90.0), &controls, 1.5, 894, 600).is_none());
        assert!(locate_geometry(r(-1.0, 0.0, 900.0, 90.0), &controls, 1.5, 960, 600).is_none());
        assert!(locate_geometry(ok, &controls, 0.0, 1920, 1084).is_none());
        assert!(locate_geometry(ok, &controls, 1.25, 0, 1084).is_none());
    }

    #[test]
    fn slot_is_screen_physical_and_26dip_bar_top() {
        let anchor = Anchor {
            left: 870,
            right: 1372,
            center: 1038,
        };
        let s = anchor_to_slot(-1920, 200, anchor, 120).unwrap();
        assert_eq!(
            s,
            Slot {
                x: -1050,
                y: 200 + 1038 - 16,
                width: 502,
                dpi: 120,
            }
        );
        let s100 = anchor_to_slot(100, 50, anchor, 96).unwrap();
        assert_eq!(
            s100,
            Slot {
                x: 970,
                y: 50 + 1038 - 13,
                width: 502,
                dpi: 96,
            }
        );
        assert!(anchor_to_slot(0, 0, anchor, 0).is_none());
    }

    #[test]
    fn host_path_rejects_unrelated_same_name_programs() {
        assert!(is_host_path(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_1.0.0.0_x64__abc\ChatGPT.exe"
        ));
        assert!(is_host_path(
            r"C:\Users\me\AppData\Local\Programs\Codex\Codex.exe"
        ));
        assert!(!is_host_path(r"C:\Tools\ChatGPT\ChatGPT.exe"));
        assert!(!is_host_path(r"C:\Tools\Codex.exe"));
        assert!(is_host_exe("ChatGPT.exe"));
        assert!(is_host_exe("codex.EXE"));
        assert!(!is_host_exe("CodexHelper.exe"));
    }
}
