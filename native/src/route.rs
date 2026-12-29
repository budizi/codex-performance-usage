//! 实时定位 Codex 桌面前台聊天，并把会话 id 解析为本地 rollout 文件。
//! 参考 legacy/Sources.cs 的 Route / Catalog，收紧为只读、参数化与本地路径校验。

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uchar, c_void, CStr, CString};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant, SystemTime};

const SQLITE_OPEN_READONLY: c_int = 1;
const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_TRANSIENT: isize = -1;

#[cfg_attr(target_env = "msvc", link(name = "winsqlite3"))]
extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut c_void,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut c_void,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut c_void,
        idx: c_int,
        text: *const c_char,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut c_void) -> c_int;
    fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_uchar;
    fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
}

#[derive(Clone, Copy)]
struct Tail {
    offset: u64,
    created: Option<SystemTime>,
}

pub struct Route {
    pid: u32,
    focus: String,
    focus_stamp: String,
    windows: HashMap<String, (String, String)>,
    tails: HashMap<String, Tail>,
    paths: Vec<String>,
    next_scan: Option<Instant>,
    readable: bool,
}

impl Route {
    pub fn new() -> Self {
        Self {
            pid: 0,
            focus: String::new(),
            focus_stamp: String::new(),
            windows: HashMap::new(),
            tails: HashMap::new(),
            paths: Vec::new(),
            next_scan: None,
            readable: false,
        }
    }

    pub fn has_log(&self) -> bool {
        self.readable
    }

    /// 读取当前 pid 的桌面日志并返回前台聊天 id；日志路径缓存 6 秒。
    pub fn current(&mut self, pid: u32) -> Option<String> {
        if pid != self.pid {
            self.reset(pid);
        }
        if pid == 0 {
            return None;
        }
        let now = Instant::now();
        if self.next_scan.is_none_or(|at| now >= at) {
            let paths = log_files(pid);
            if self.paths.iter().any(|p| !paths.contains(p)) {
                self.reset(pid);
            }
            self.paths = paths;
            self.next_scan = Some(now + Duration::from_secs(6));
        }
        let mut readable = false;
        let paths = self.paths.clone();
        for path in paths {
            let mut file = match File::open(&path) {
                Ok(file) => file,
                Err(err) => {
                    if err.kind() == ErrorKind::NotFound {
                        self.tails.remove(&path);
                        self.next_scan = None;
                    }
                    continue;
                }
            };
            let meta = match file.metadata() {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            readable = true;
            let len = meta.len();
            let created = meta.created().ok();
            let old = self.tails.get(&path).copied();
            let start = match old {
                Some(state) => {
                    let same = match (state.created, created) {
                        (Some(a), Some(b)) => a == b,
                        _ => true,
                    };
                    if !same || state.offset > len {
                        // The old focus and any route from the previous file
                        // are untrusted until a complete new scan.
                        self.reset(pid);
                        return None;
                    } else if state.offset == len {
                        continue;
                    } else {
                        state.offset
                    }
                }
                None => 0,
            };
            if let Some(offset) = tail_from(&mut file, start, |line| self.take(line)) {
                self.tails.insert(path, Tail { offset, created });
            }
        }
        self.readable = readable;
        if !readable {
            return None;
        }
        self.selected()
    }

    /// 以只读方式按主键查询 state_N.sqlite，并校验 rollout 位于会话目录内。
    pub fn resolve(id: &str) -> Option<PathBuf> {
        if id.is_empty() || id.contains('\0') || id.len() > c_int::MAX as usize {
            return None;
        }
        let configured = std::env::var_os("CODEX_HOME").map(|v| v.to_string_lossy().into_owned());
        let home = data_home_from(configured.as_deref())?;
        let path = resolve_in(&home, id)?;
        // Revalidate after junction/symlink resolution, not only the index spelling.
        let root = std::fs::canonicalize(&home).ok()?;
        let real = std::fs::canonicalize(path).ok()?;
        session_file(root.to_str()?, real.to_str()?)
    }

    fn reset(&mut self, pid: u32) {
        self.pid = pid;
        self.focus.clear();
        self.focus_stamp.clear();
        self.windows.clear();
        self.tails.clear();
        self.paths.clear();
        self.next_scan = None;
        self.readable = false;
    }

    fn selected(&self) -> Option<String> {
        if let Some((_, id)) = self.windows.get(&self.focus) {
            return if id.is_empty() {
                None
            } else {
                Some(id.clone())
            };
        }
        if self.focus.is_empty() && self.windows.len() == 1 {
            if let Some((_, id)) = self.windows.values().next() {
                return if id.is_empty() {
                    None
                } else {
                    Some(id.clone())
                };
            }
        }
        None
    }

    fn take(&mut self, line: &str) {
        let Some(stamp) = line.get(..24) else {
            return;
        };
        if line.contains("IAB_LIFECYCLE received browser sidebar owner sync ") {
            if let Some((path, win)) = parse_owner(line) {
                let replace = match self.windows.get(win) {
                    Some((old, _)) => stamp >= old.as_str(),
                    None => true,
                };
                if replace {
                    let id = local_id(path);
                    self.windows
                        .insert(win.to_string(), (stamp.to_string(), id));
                }
            }
        }
        if line.contains("rendererWindowFocused=true") && stamp >= self.focus_stamp.as_str() {
            if let Some(win) = parse_focus(line) {
                self.focus.clear();
                self.focus.push_str(win);
                self.focus_stamp.clear();
                self.focus_stamp.push_str(stamp);
            }
        }
    }
}

/// 模块级便捷入口，等价于 `Route::resolve`。
pub fn resolve(id: &str) -> Option<PathBuf> {
    Route::resolve(id)
}

fn parse_owner(line: &str) -> Option<(&str, &str)> {
    const KEY: &str = "ownerRoutePath=";
    let mut search = 0usize;
    while let Some(rel) = line[search..].find(KEY) {
        let value_start = search + rel + KEY.len();
        let rest = &line[value_start..];
        let value_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if value_len > 0 {
            let after = &rest[value_len..];
            if let Some(w) = after.strip_prefix(" windowId=") {
                let digits = w.bytes().take_while(|b| b.is_ascii_digit()).count();
                if digits > 0 {
                    return Some((&rest[..value_len], &w[..digits]));
                }
            }
        }
        search = value_start;
    }
    None
}

fn parse_focus(line: &str) -> Option<&str> {
    const KEY: &str =
        "rendererWindowAppearance=primary rendererWindowFocused=true rendererWindowId=";
    let mut search = 0usize;
    while let Some(rel) = line[search..].find(KEY) {
        let start = search + rel + KEY.len();
        let rest = &line[start..];
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            return Some(&rest[..digits]);
        }
        search = start;
    }
    None
}

fn local_id(path: &str) -> String {
    let Some(rest) = path.strip_prefix("/local/") else {
        return String::new();
    };
    let seg = rest.split(['/', '?', '#']).next().unwrap_or("");
    if is_guid(seg) {
        seg.to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn is_guid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn data_home_from(configured: Option<&str>) -> Option<String> {
    match configured {
        Some(value) if !value.trim().is_empty() => full_local(value),
        _ => {
            let profile = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
            let base = full_local(&profile.to_string_lossy())?;
            Some(join_path(&base, ".codex"))
        }
    }
}

fn join_path(base: &str, rel: &str) -> String {
    if base.ends_with('\\') {
        format!("{}{}", base, rel)
    } else {
        format!("{}\\{}", base, rel)
    }
}

/// 规范化本地绝对路径；拒绝 UNC、相对路径、NUL 与驱动器盘符后的冒号。
fn full_local(path: &str) -> Option<String> {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    if p.contains('\0') {
        return None;
    }
    let bytes = p.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !(bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return None;
    }
    if p[3..].contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in p[3..].split(['\\', '/']) {
        match comp {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let mut out = String::with_capacity(p.len() + 2);
    out.push(drive);
    out.push_str(":\\");
    out.push_str(&parts.join("\\"));
    Some(out)
}

fn session_file(home: &str, file: &str) -> Option<PathBuf> {
    let raw = file.strip_prefix(r"\\?\").unwrap_or(file);
    if raw.contains('\0') || !raw.to_ascii_lowercase().ends_with(".jsonl") {
        return None;
    }
    let norm = full_local(raw)?;
    let home = full_local(home)?;
    let lower = norm.to_ascii_lowercase();
    for folder in ["sessions", "archived_sessions"] {
        let prefix = format!("{}\\", join_path(&home, folder).to_ascii_lowercase());
        if lower.starts_with(&prefix) {
            return Some(PathBuf::from(norm));
        }
    }
    None
}

fn strip_link_prefix(path: &str) -> &str {
    path.strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix(r"\??\"))
        .unwrap_or(path)
}

fn read_link_target(path: &str) -> Option<String> {
    let mut current = PathBuf::from(path);
    let mut changed = false;
    for _ in 0..8 {
        match std::fs::read_link(&current) {
            Ok(target) => {
                changed = true;
                let text = target.to_string_lossy();
                let text = strip_link_prefix(&text);
                let next = if full_local(text).is_some() {
                    PathBuf::from(text)
                } else {
                    current
                        .parent()
                        .map(|parent| parent.join(text))
                        .unwrap_or_else(|| PathBuf::from(text))
                };
                current = PathBuf::from(full_local(&next.to_string_lossy())?);
            }
            Err(_) => break,
        }
    }
    if changed {
        Some(current.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn dir_aliases(home: &str) -> Vec<String> {
    let mut list = vec![home.to_string()];
    let push = |candidate: String, list: &mut Vec<String>| {
        if !list
            .iter()
            .any(|item| item.eq_ignore_ascii_case(&candidate))
        {
            list.push(candidate);
        }
    };
    if let Some(target) = read_link_target(home) {
        push(target, &mut list);
    }
    if let Ok(canonical) = std::fs::canonicalize(home) {
        let text = canonical.to_string_lossy();
        if let Some(norm) = full_local(strip_link_prefix(&text)) {
            push(norm, &mut list);
        }
    }
    list
}

fn index_path(home: &str) -> Option<String> {
    let entries = std::fs::read_dir(home).ok()?;
    let mut best: Option<(u64, String)> = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("state_") else {
            continue;
        };
        let Some(digits) = rest.strip_suffix(".sqlite") else {
            continue;
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(version) = digits.parse::<u64>() else {
            continue;
        };
        if version == 0 {
            continue;
        }
        if !entry.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
            continue;
        }
        if best.as_ref().is_none_or(|(v, _)| version > *v) {
            best = Some((version, entry.path().to_string_lossy().into_owned()));
        }
    }
    best.map(|(_, path)| path)
}

fn lookup(home: &str, id: &str) -> Option<String> {
    let index = index_path(home)?;
    let cpath = CString::new(index).ok()?;
    let sql = CString::new("SELECT rollout_path FROM threads WHERE id=?1").ok()?;
    unsafe {
        let mut db: *mut c_void = null_mut();
        if sqlite3_open_v2(cpath.as_ptr(), &mut db, SQLITE_OPEN_READONLY, null_mut()) != SQLITE_OK {
            if !db.is_null() {
                sqlite3_close(db);
            }
            return None;
        }
        let mut out = None;
        let mut stmt: *mut c_void = null_mut();
        if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut stmt, null_mut()) == SQLITE_OK {
            let bound = sqlite3_bind_text(
                stmt,
                1,
                id.as_ptr() as *const c_char,
                id.len() as c_int,
                SQLITE_TRANSIENT,
            );
            if bound == SQLITE_OK && sqlite3_step(stmt) == SQLITE_ROW {
                let text = sqlite3_column_text(stmt, 0);
                if !text.is_null() {
                    out = Some(
                        CStr::from_ptr(text as *const c_char)
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
            sqlite3_finalize(stmt);
        }
        sqlite3_close(db);
        out
    }
}

fn resolve_in(home: &str, id: &str) -> Option<PathBuf> {
    let home = full_local(home)?;
    let raw = lookup(&home, id)?;
    for base in dir_aliases(&home) {
        if let Some(path) = session_file(&base, &raw) {
            return Some(path);
        }
    }
    None
}

fn local_app_data() -> Option<String> {
    let raw = std::env::var_os("LOCALAPPDATA")?;
    full_local(&raw.to_string_lossy())
}

fn log_files(pid: u32) -> Vec<String> {
    let Some(local) = local_app_data() else {
        return Vec::new();
    };
    log_files_in(&local, pid)
}

fn log_files_in(local: &str, pid: u32) -> Vec<String> {
    let packaged = join_path(
        local,
        r"Packages\OpenAI.Codex_2p2nqsd0c76g0\LocalCache\Local",
    );
    let mut found: Vec<(SystemTime, String, String)> = Vec::new();
    for base in [packaged, local.to_string()] {
        let dir = join_path(&base, r"Codex\Logs");
        collect_logs(Path::new(&dir), pid, 0, &mut found);
    }
    found.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (_, path, name) in found {
        if seen.insert(name) {
            out.push(path);
            if out.len() >= 6 {
                break;
            }
        }
    }
    out.reverse();
    out
}

fn collect_logs(dir: &Path, pid: u32, depth: u32, out: &mut Vec<(SystemTime, String, String)>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if kind.is_symlink() {
                continue;
            }
            collect_logs(&entry.path(), pid, depth + 1, out);
        } else if kind.is_file() && matches_log_name(&name, pid) {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((
                modified,
                entry.path().to_string_lossy().into_owned(),
                name.to_ascii_lowercase(),
            ));
        }
    }
}

fn matches_log_name(name: &str, pid: u32) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(body) = lower.strip_prefix("codex-desktop-") else {
        return false;
    };
    let Some(body) = body.strip_suffix(".log") else {
        return false;
    };
    body.contains(&format!("-{}-t0-", pid))
}

/// 从 `start` 读取到 EOF，只回调完整换行结尾的行，返回最后完整行的结束偏移。
fn tail_from(file: &mut File, start: u64, mut take: impl FnMut(&str)) -> Option<u64> {
    const MAX_LINE: usize = 4 * 1024 * 1024;
    if file.seek(SeekFrom::Start(start)).is_err() {
        return None;
    }
    let mut buf = [0u8; 65536];
    let mut partial: Vec<u8> = Vec::new();
    let mut skip = false;
    let mut base = start;
    let mut complete = start;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(ref err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        let mut i = 0usize;
        while i < n {
            if let Some(rel) = buf[i..n].iter().position(|&b| b == b'\n') {
                let end = i + rel;
                let seg = &buf[i..end];
                if skip {
                    skip = false;
                } else if partial.is_empty() {
                    emit_line(seg, &mut take);
                } else {
                    if partial.len() <= MAX_LINE.saturating_sub(seg.len()) {
                        partial.extend_from_slice(seg);
                        emit_line(&partial, &mut take);
                    }
                    partial.clear();
                }
                complete = base + end as u64 + 1;
                i = end + 1;
            } else {
                let seg = &buf[i..n];
                if !skip {
                    if partial.len() <= MAX_LINE.saturating_sub(seg.len()) {
                        partial.extend_from_slice(seg);
                    } else {
                        partial.clear();
                        skip = true;
                    }
                }
                i = n;
            }
        }
        base += n as u64;
    }
    Some(complete)
}

fn emit_line(bytes: &[u8], take: &mut impl FnMut(&str)) {
    if bytes.is_empty() {
        return;
    }
    let decoded = String::from_utf8_lossy(bytes);
    let text = decoded.as_ref();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.trim_end_matches('\r');
    if !text.is_empty() {
        take(text);
    }
}

// Older databases with no owner column deliberately fall back to the current chat.
pub fn peers(id: &str) -> Option<Vec<(String, PathBuf)>> {
    let configured = std::env::var_os("CODEX_HOME").map(|v| v.to_string_lossy().into_owned());
    let home = data_home_from(configured.as_deref())?;
    let db_path = CString::new(index_path(&home)?).ok()?;
    let root = std::fs::canonicalize(&home).ok()?;
    let bases = dir_aliases(&home);
    let q=c"SELECT id,rollout_path FROM threads WHERE creator_account_id=(SELECT NULLIF(creator_account_id,'') FROM threads WHERE id=?1) AND id!=?1 AND updated_at>=strftime('%s','now')-1209780 ORDER BY updated_at DESC LIMIT 1000";
    let mut rows = Vec::new();
    unsafe {
        let mut db = null_mut();
        if sqlite3_open_v2(db_path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, null_mut()) != SQLITE_OK
        {
            if !db.is_null() {
                sqlite3_close(db);
            }
            return None;
        }
        let mut stmt = null_mut();
        let mut ok = false;
        if sqlite3_prepare_v2(db, q.as_ptr(), -1, &mut stmt, null_mut()) == SQLITE_OK {
            if sqlite3_bind_text(
                stmt,
                1,
                id.as_ptr().cast(),
                id.len() as c_int,
                SQLITE_TRANSIENT,
            ) == SQLITE_OK
            {
                loop {
                    match sqlite3_step(stmt) {
                        SQLITE_ROW => {
                            let col = |i| {
                                let ptr = sqlite3_column_text(stmt, i);
                                (!ptr.is_null()).then(|| {
                                    CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned()
                                })
                            };
                            if let (Some(id), Some(path)) = (col(0), col(1)) {
                                rows.push((id, path))
                            }
                        }
                        101 => {
                            ok = true;
                            break;
                        }
                        _ => break,
                    }
                }
            }
            sqlite3_finalize(stmt);
        }
        sqlite3_close(db);
        if !ok {
            return None;
        }
    }
    Some(
        rows.into_iter()
            .filter_map(|(id, path)| {
                let resolved = bases.iter().find_map(|base| session_file(base, &path))?;
                let real = std::fs::canonicalize(resolved).ok()?;
                Some((id, session_file(root.to_str()?, real.to_str()?)?))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn ts() -> &'static str {
        "2025-01-01T00:00:00.000Z"
    }

    fn owner_line(stamp: &str, path: &str, win: &str) -> String {
        format!(
            "{} INFO IAB_LIFECYCLE received browser sidebar owner sync ownerRoutePath={} windowId={}",
            stamp, path, win
        )
    }

    fn focus_line(stamp: &str, win: &str) -> String {
        format!(
            "{} INFO rendererWindowAppearance=primary rendererWindowFocused=true rendererWindowId={}",
            stamp, win
        )
    }

    fn feed(route: &mut Route, line: &str) {
        route.take(line);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let nanos = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "codex-route-{}-{}-{}-{}",
                tag,
                std::process::id(),
                nanos,
                SEQ.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn local_route_and_focus() {
        let guid = "A1B2C3D4-E5F6-4789-8ABC-DEF012345678";
        let mut route = Route::new();
        feed(
            &mut route,
            &owner_line(ts(), &format!("/local/{}", guid), "7"),
        );
        feed(&mut route, &focus_line(ts(), "8"));
        assert_eq!(route.selected(), None);
        feed(&mut route, &focus_line(ts(), "7"));
        assert_eq!(
            route.selected().as_deref(),
            Some("a1b2c3d4-e5f6-4789-8abc-def012345678")
        );
        assert_eq!(
            local_id(&format!("/local/{}?x=1", guid)),
            guid.to_ascii_lowercase()
        );
        assert_eq!(
            local_id(&format!("/local/{}#frag", guid)),
            guid.to_ascii_lowercase()
        );
        assert_eq!(local_id("/local/not-a-guid"), "");
        assert_eq!(local_id("/remote/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"), "");
        assert_eq!(local_id("/local/"), "");
    }

    #[test]
    fn non_local_clears_window() {
        let guid = "A1B2C3D4-E5F6-4789-8ABC-DEF012345678";
        let later = "2025-01-01T00:00:01.000Z";
        let mut route = Route::new();
        feed(
            &mut route,
            &owner_line(ts(), &format!("/local/{}", guid), "1"),
        );
        feed(&mut route, &focus_line(ts(), "1"));
        assert!(route.selected().is_some());
        feed(&mut route, &owner_line(later, "/other/chat", "1"));
        assert_eq!(route.selected(), None);
        // 更晚的非本地路由即使后面出现旧本地路由，也不能恢复。
        feed(
            &mut route,
            &owner_line(ts(), &format!("/local/{}", guid), "1"),
        );
        assert_eq!(route.selected(), None);
        feed(&mut route, &owner_line(later, "/local/bad-guid", "1"));
        assert_eq!(route.selected(), None);
    }

    #[test]
    fn multiple_windows_do_not_guess() {
        let a = "11111111-1111-1111-1111-111111111111";
        let b = "22222222-2222-2222-2222-222222222222";
        let mut route = Route::new();
        feed(&mut route, &owner_line(ts(), &format!("/local/{}", a), "1"));
        feed(&mut route, &owner_line(ts(), &format!("/local/{}", b), "2"));
        assert_eq!(route.selected(), None);
        feed(&mut route, &focus_line(ts(), "2"));
        assert_eq!(route.selected().as_deref(), Some(b));
        feed(&mut route, &focus_line("2025-01-01T00:00:02.000Z", "99"));
        assert_eq!(route.selected(), None);
        // 旧焦点事件不会覆盖新焦点。
        feed(&mut route, &focus_line(ts(), "1"));
        assert_eq!(route.selected(), None);
    }

    #[test]
    fn single_window_without_focus_falls_back() {
        let a = "11111111-1111-1111-1111-111111111111";
        let mut route = Route::new();
        feed(&mut route, &owner_line(ts(), &format!("/local/{}", a), "5"));
        assert_eq!(route.selected().as_deref(), Some(a));
    }

    #[test]
    fn trigger_markers_are_required() {
        let a = "11111111-1111-1111-1111-111111111111";
        let mut route = Route::new();
        feed(
            &mut route,
            &format!("{} ownerRoutePath=/local/{} windowId=1", ts(), a),
        );
        feed(
            &mut route,
            &format!("{} rendererWindowFocused=true rendererWindowId=1", ts()),
        );
        assert_eq!(route.selected(), None);
        feed(&mut route, "short");
    }

    #[test]
    fn pid_change_resets_state() {
        let a = "11111111-1111-1111-1111-111111111111";
        let mut route = Route::new();
        route.pid = 10;
        feed(&mut route, &owner_line(ts(), &format!("/local/{}", a), "1"));
        feed(&mut route, &focus_line(ts(), "1"));
        route.tails.insert(
            "x".to_string(),
            Tail {
                offset: 5,
                created: None,
            },
        );
        route.paths.push("x".to_string());
        assert_eq!(route.current(0), None);
        assert!(route.windows.is_empty());
        assert!(route.focus.is_empty());
        assert!(route.focus_stamp.is_empty());
        assert!(route.tails.is_empty());
        assert!(route.paths.is_empty());
        assert_eq!(route.pid, 0);
    }

    #[test]
    fn full_path_validation() {
        assert_eq!(
            full_local(r"c:\A\b\.\c\..\d.jsonl"),
            Some(r"C:\A\b\d.jsonl".to_string())
        );
        assert_eq!(full_local(r"\\?\C:\x\y"), Some(r"C:\x\y".to_string()));
        assert_eq!(full_local(r"C:/x/y"), Some(r"C:\x\y".to_string()));
        assert_eq!(full_local(r"C:\"), Some(r"C:\".to_string()));
        assert_eq!(full_local(r"\\server\share\x"), None);
        assert_eq!(full_local(r"//server/share/x"), None);
        assert_eq!(full_local(r"\\?\UNC\server\share\x"), None);
        assert_eq!(full_local(r"relative\x"), None);
        assert_eq!(full_local("C:\\x\0y"), None);
        assert_eq!(full_local(r"C:\x\a.jsonl:stream"), None);
        assert_eq!(full_local(r"C:x\y"), None);
    }

    #[test]
    fn session_file_boundaries() {
        let home = r"C:\Users\u\.codex";
        let home_link = r"D:\real\.codex";
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessions\2025\a.jsonl"),
            Some(PathBuf::from(r"C:\Users\u\.codex\sessions\2025\a.jsonl"))
        );
        assert_eq!(
            session_file(home, r"\\?\C:\Users\u\.codex\archived_sessions\a.JSONL"),
            Some(PathBuf::from(
                r"C:\Users\u\.codex\archived_sessions\a.JSONL"
            ))
        );
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessions\a.jsonl"),
            Some(PathBuf::from(r"C:\Users\u\.codex\sessions\a.jsonl"))
        );
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessions\a.txt"),
            None
        );
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessionsx\a.jsonl"),
            None
        );
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessions\..\evil.jsonl"),
            None
        );
        assert_eq!(session_file(home, r"C:\Users\u\.codex\other\a.jsonl"), None);
        assert_eq!(
            session_file(home, r"C:\Users\u\.codex\sessions\a.jsonl:ads"),
            None
        );
        assert_eq!(session_file(home, r"\\server\share\sessions\a.jsonl"), None);
        assert_eq!(session_file(home, r"\\?\UNC\server\share\a.jsonl"), None);
        assert_eq!(
            session_file(home_link, r"C:\Users\u\.codex\sessions\a.jsonl"),
            None
        );
        assert_eq!(
            session_file(home_link, r"C:\Users\u\.codex\sessions\a.jsonl"),
            None
        );
        assert_eq!(
            session_file(home_link, r"D:\real\.codex\sessions\a.jsonl"),
            Some(PathBuf::from(r"D:\real\.codex\sessions\a.jsonl"))
        );
    }

    #[test]
    fn log_name_filter() {
        assert!(matches_log_name("codex-desktop-x-123-t0-2025.log", 123));
        assert!(matches_log_name("CODEX-DESKTOP-A-123-T0-Y.LOG", 123));
        assert!(matches_log_name("codex-desktop--123-t0-.log", 123));
        assert!(!matches_log_name("codex-desktop-x-123-t0-2025.log", 12));
        assert!(!matches_log_name("codex-desktop-x-8123-t0-2025.log", 123));
        assert!(!matches_log_name("other-x-123-t0-2025.log", 123));
        assert!(!matches_log_name("codex-desktop-x-123-t0-2025.txt", 123));
        assert!(!matches_log_name("codex-desktop-x-123-t1-2025.log", 123));
    }

    #[test]
    fn log_discovery_searches_both_dirs_and_limits() {
        let tmp = TempDir::new("logs");
        let local = tmp.0.to_string_lossy().into_owned();
        let packaged = tmp
            .0
            .join("Packages/OpenAI.Codex_2p2nqsd0c76g0/LocalCache/Local/Codex/Logs");
        let normal = tmp.0.join("Codex/Logs");
        let nested = packaged.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&normal).unwrap();
        let p1 = nested.join("codex-desktop-a-42-t0-one.log");
        let p2 = normal.join("codex-desktop-b-42-t0-two.log");
        let ignored_pid = normal.join("codex-desktop-b-43-t0-three.log");
        let ignored_name = normal.join("codex-desktop-b-42-t0-notlog.txt");
        for p in [&p1, &p2, &ignored_pid, &ignored_name] {
            std::fs::write(p, "x\n").unwrap();
        }
        let found = log_files_in(&local, 42);
        assert_eq!(found.len(), 2);
        let lower: Vec<String> = found.iter().map(|p| p.to_ascii_lowercase()).collect();
        assert!(lower.contains(&p1.to_string_lossy().replace('/', "\\").to_ascii_lowercase()));
        assert!(lower.contains(&p2.to_string_lossy().replace('/', "\\").to_ascii_lowercase()));
        for extra in 0..8 {
            std::fs::write(
                normal.join(format!("codex-desktop-c-42-t0-{:02}.log", extra)),
                "x\n",
            )
            .unwrap();
        }
        assert_eq!(log_files_in(&local, 42).len(), 6);
        assert!(log_files_in(&local, 999).is_empty());
    }

    #[test]
    fn tail_resumes_after_half_line() {
        let tmp = TempDir::new("tail");
        let path = tmp.0.join("app.log");
        std::fs::write(&path, "line1\nline2\npart").unwrap();
        let mut file = File::open(&path).unwrap();
        let mut lines = Vec::new();
        let offset = tail_from(&mut file, 0, |line| lines.push(line.to_string())).unwrap();
        assert_eq!(lines, vec!["line1", "line2"]);
        assert_eq!(offset, "line1\nline2\n".len() as u64);
        drop(file);
        let mut append = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        use std::io::Write;
        append.write_all(b"ial\nline3\nhalf").unwrap();
        drop(append);
        let mut file = File::open(&path).unwrap();
        let mut lines = Vec::new();
        let offset = tail_from(&mut file, offset, |line| lines.push(line.to_string())).unwrap();
        assert_eq!(lines, vec!["partial", "line3"]);
        assert_eq!(offset, "line1\nline2\npartial\nline3\n".len() as u64);
    }

    #[test]
    fn tail_handles_crlf_bom_empty_and_truncate() {
        let tmp = TempDir::new("tail2");
        let path = tmp.0.join("app.log");
        std::fs::write(&path, "\u{feff}hello\r\n\r\nworld\r\nno-newline").unwrap();
        let mut file = File::open(&path).unwrap();
        let mut lines = Vec::new();
        let offset = tail_from(&mut file, 0, |line| lines.push(line.to_string())).unwrap();
        assert_eq!(lines, vec!["hello", "world"]);
        // 模拟截断后从 0 恢复。
        std::fs::write(&path, "fresh\n").unwrap();
        let mut file = File::open(&path).unwrap();
        let mut lines = Vec::new();
        let offset2 = tail_from(&mut file, 0, |line| lines.push(line.to_string())).unwrap();
        assert!(offset > offset2);
        assert_eq!(lines, vec!["fresh"]);
        assert_eq!(offset2, 6);
    }

    #[cfg_attr(target_env = "msvc", link(name = "winsqlite3"))]
    extern "C" {
        fn sqlite3_exec(
            db: *mut c_void,
            sql: *const c_char,
            callback: *mut c_void,
            arg: *mut c_void,
            errmsg: *mut *mut c_char,
        ) -> c_int;
    }

    fn make_db(dir: &Path, version: u32, rows: &[(&str, &str)]) -> String {
        let path = dir.join(format!("state_{}.sqlite", version));
        let cpath = CString::new(path.to_string_lossy().as_bytes()).unwrap();
        unsafe {
            let mut db: *mut c_void = null_mut();
            assert_eq!(
                sqlite3_open_v2(cpath.as_ptr(), &mut db, 2 | 4, null_mut()),
                0
            );
            let create =
                CString::new("CREATE TABLE threads(id TEXT PRIMARY KEY, rollout_path TEXT);")
                    .unwrap();
            assert_eq!(
                sqlite3_exec(db, create.as_ptr(), null_mut(), null_mut(), null_mut()),
                0
            );
            for (id, rollout) in rows {
                let id = id.replace('\'', "''");
                let rollout = rollout.replace('\'', "''");
                let sql = CString::new(format!(
                    "INSERT INTO threads(id, rollout_path) VALUES('{}','{}');",
                    id, rollout
                ))
                .unwrap();
                assert_eq!(
                    sqlite3_exec(db, sql.as_ptr(), null_mut(), null_mut(), null_mut()),
                    0
                );
            }
            sqlite3_close(db);
        }
        path.to_string_lossy().into_owned()
    }

    fn same_path(actual: &Path, expected: &Path) -> bool {
        actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy())
    }

    #[test]
    fn resolve_uses_highest_state_readonly_and_primary_key() {
        let tmp = TempDir::new("resolve");
        let home = tmp.0.join("codex-home");
        let sessions = home.join("sessions").join("2025");
        let archived = home.join("archived_sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&archived).unwrap();
        let good = sessions.join("good.jsonl");
        let quoted = sessions.join("quo'te.jsonl");
        let archived_file = archived.join("v10.jsonl");
        for p in [&good, &quoted, &archived_file] {
            std::fs::write(p, "{}\n").unwrap();
        }
        let good_s = good.to_string_lossy().into_owned();
        let quoted_s = quoted.to_string_lossy().into_owned();
        let archived_s = archived_file.to_string_lossy().into_owned();
        let outside = tmp.0.join("outside.jsonl").to_string_lossy().into_owned();
        let traversal = format!(r"{}\..\..\outside.jsonl", sessions.to_string_lossy());
        let unc = r"\\server\share\sessions\x.jsonl";
        let home_s = home.to_string_lossy().into_owned();
        make_db(
            &home,
            2,
            &[("v2", &format!(r"{}\v2.jsonl", sessions.to_string_lossy()))],
        );
        make_db(
            &home,
            10,
            &[
                ("main", &good_s),
                ("q", &quoted_s),
                ("arch", &archived_s),
                ("outside", &outside),
                ("trav", &traversal),
                ("unc", unc),
                ("bad", &format!(r"{}\bad.txt", sessions.to_string_lossy())),
            ],
        );
        assert_eq!(resolve_in(&home_s, "v2"), None);
        let main = resolve_in(&home_s, "main").unwrap();
        assert!(same_path(&main, &good));
        let arch = resolve_in(&home_s, "arch").unwrap();
        assert!(same_path(&arch, &archived_file));
        assert!(resolve_in(&home_s, "q").is_some());
        assert_eq!(resolve_in(&home_s, "outside"), None);
        assert_eq!(resolve_in(&home_s, "trav"), None);
        assert_eq!(resolve_in(&home_s, "unc"), None);
        assert_eq!(resolve_in(&home_s, "bad"), None);
        assert_eq!(resolve_in(&home_s, "missing"), None);
        assert_eq!(resolve_in(&home_s, "main' OR '1'='1"), None);
        assert_eq!(resolve_in(&home_s, ""), None);
        assert_eq!(resolve_in("relative-home", "main"), None);
        assert_eq!(resolve_in(r"\\server\share\home", "main"), None);
    }

    #[test]
    fn resolve_without_index_is_none() {
        let tmp = TempDir::new("noindex");
        let home = tmp.0.to_string_lossy().into_owned();
        assert_eq!(resolve_in(&home, "main"), None);
        assert_eq!(resolve_in(&home, "a\0b"), None);
    }

    #[test]
    fn home_validation_from_configured() {
        assert_eq!(
            data_home_from(Some(r"C:\Users\u\.codex")),
            Some(r"C:\Users\u\.codex".to_string())
        );
        assert_eq!(
            data_home_from(Some(r"C:\Users\u\.codex\.")),
            Some(r"C:\Users\u\.codex".to_string())
        );
        assert_eq!(data_home_from(Some(r"\\server\share\.codex")), None);
        assert_eq!(data_home_from(Some(r"relative\.codex")), None);
        assert_eq!(data_home_from(Some("C:\\x\0y")), None);
    }

    #[test]
    fn switch_while_appending() {
        // Isolate environment overrides from other tests in the same test binary.
        if std::env::var_os("CPU_SYNTHETIC").is_none() {
            let tmp = TempDir::new("e2e");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "route::tests::switch_while_appending"])
                .env("CPU_SYNTHETIC", "1")
                .env("CODEX_HOME", &tmp.0)
                .env("LOCALAPPDATA", &tmp.0)
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        use std::fs::{self, OpenOptions};
        use std::io::Write;
        let base = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
        assert!(base
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("codex-route-e2e-"));
        fs::create_dir_all(base.join("sessions")).unwrap();
        fs::create_dir_all(base.join("Codex/Logs")).unwrap();
        let a = "11111111-1111-1111-1111-111111111111";
        let b = "22222222-2222-2222-2222-222222222222";
        let path = |id: &str| base.join("sessions").join(format!("{id}.jsonl"));
        let event = |id: &str, n: u64| {
            serde_json::json!({"type":"token_usage_record","timestamp":ts(),
            "payload":{"thread_id":id,"turn_id":"t","response_id":n.to_string(),"usage":{"total_tokens":n},"thread_token_usage":{"total_tokens":n}}}).to_string()+"\n"
        };
        for (id, n) in [(a, 100), (b, 200)] {
            fs::write(
                path(id),
                serde_json::json!({"type":"session_meta","payload":{"id":id}}).to_string()
                    + "\n"
                    + &event(id, n),
            )
            .unwrap();
        }
        make_db(
            &base,
            5,
            &[
                (a, path(a).to_str().unwrap()),
                (b, path(b).to_str().unwrap()),
            ],
        );
        let log_path = base.join("Codex/Logs/codex-desktop-x-42-t0-demo.log");
        let mut log = File::create(&log_path).unwrap();
        writeln!(log, "{}", focus_line(ts(), "1")).unwrap();
        let mut select = |name: &str| writeln!(log, "{}", owner_line(ts(), name, "1")).unwrap();
        select(&format!("/local/{a}"));
        let feed = std::sync::Arc::new(crate::Feed::default());
        let tx = crate::start_workers(0, feed.clone(), true).target;
        tx.send(Some((1, 42))).unwrap();
        let wait = |id: Option<&str>, total: Option<u64>| {
            for _ in 0..150 {
                let v = feed.view.lock().unwrap().clone();
                if v.target == (1, 42)
                    && v.id.as_deref() == id
                    && v.stats.total == total
                    && (total.is_none() || v.stats.complete)
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            panic!("Missing expected aggregate {total:?}");
        };
        wait(Some(a), Some(100));
        select(&format!("/local/{b}"));
        wait(Some(b), Some(200));
        let mut fa = OpenOptions::new().append(true).open(path(a)).unwrap();
        fa.write_all(event(a, 300).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(420));
        wait(Some(b), Some(200));
        select(&format!("/local/{a}"));
        wait(Some(a), Some(300));
        select("/remote/unsupported");
        wait(None, None);
        select(&format!("/local/{b}"));
        wait(Some(b), Some(200));
        log.set_len(0).unwrap();
        wait(None, None);
        fs::write(
            &log_path,
            format!(
                "{}\n{}\n",
                focus_line(ts(), "2"),
                owner_line(ts(), &format!("/local/{a}"), "2")
            ),
        )
        .unwrap();
        wait(Some(a), Some(300));
        let mut multi = OpenOptions::new().append(true).open(&log_path).unwrap();
        writeln!(multi, "{}", owner_line(ts(), &format!("/local/{b}"), "3")).unwrap();
        for id in ["3", "2", "3", "2", "3"] {
            writeln!(multi, "{}", focus_line(ts(), id)).unwrap();
        }
        wait(Some(b), Some(200));
        writeln!(multi, "{}", focus_line(ts(), "4")).unwrap();
        wait(None, None);
        writeln!(multi, "{}", focus_line(ts(), "2")).unwrap();
        wait(Some(a), Some(300));
        tx.send(None).unwrap();
    }
}
