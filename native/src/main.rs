#![windows_subsystem = "windows"]
core::arch::global_asm!(include_str!(concat!(env!("OUT_DIR"), "/icon.s")));
mod data;
mod follow;
mod history;
mod host;
mod layer;
mod live;
mod measure;
mod model;
mod paint;
mod quota;
mod route;
mod ui;

use host::Placement;
use model::{Slot, Stats};
use std::{
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
type Target = (isize, u32);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[derive(Default, Clone)]
struct Frame {
    target: Target,
    id: Option<String>,
    stats: Stats,
}
#[derive(Default)]
struct Feed {
    view: Mutex<Frame>,
    live: Mutex<Option<(Target, String, f64, Instant)>>,
    anchor: Mutex<Option<(Target, Placement, Instant)>>,
}
fn changed(bar: isize) {
    if bar == 0 {
        return;
    }
    unsafe {
        PostMessageW(bar as HWND, WM_APP + 1, 0, 0);
    }
}

enum LocateRequest {
    Target(Option<Target>),
    Focus,
}
struct Workers {
    target: mpsc::Sender<Option<Target>>,
    locate: mpsc::Sender<LocateRequest>,
}
fn start_workers(bar: isize, feed: Arc<Feed>, floating: bool) -> Workers {
    let (tx, rx) = mpsc::channel::<Option<Target>>();
    let (pos, updates) = mpsc::channel::<LocateRequest>();
    let workers = Workers {
        target: tx,
        locate: pos.clone(),
    };
    {
        let f = feed.clone();
        thread::spawn(move || {
            let mut locator = host::Locator::new();
            let mut target = None;
            let clock = Instant::now();
            let mut due = Instant::now();
            let mut reset_live = true;
            let mut sample_due = due;
            let mut interval = 450;
            let mut stream = live::Window::default();
            let mut pause = Duration::from_secs(60);
            loop {
                match updates.recv_timeout(pause) {
                    Ok(first) => {
                        for request in std::iter::once(first).chain(updates.try_iter()) {
                            if let LocateRequest::Target(v) = request {
                                target = v;
                                reset_live = true;
                                sample_due = Instant::now();
                                stream = live::Window::default();
                                *f.live.lock().unwrap() = None;
                            }
                        }
                        due = Instant::now();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
                pause = Duration::from_secs(60);
                let Some(key) = target else {
                    *f.anchor.lock().unwrap() = None;
                    continue;
                };
                if bar != 0 && unsafe { GetForegroundWindow() } as isize != key.0 {
                    pause = Duration::from_millis(900);
                    continue;
                }
                if Instant::now() >= due {
                    let slot = match locator.as_mut() {
                        Some(l) => l.locate(key.0, floating),
                        None => floating.then_some(Placement::Floating),
                    };
                    let mut a = f.anchor.lock().unwrap();
                    if let Some(s) = slot {
                        let moved = a.as_ref().map(|(k, s, _)| (*k, *s)) != Some((key, s));
                        *a = Some((key, s, Instant::now()));
                        interval = if moved { 450 } else { (interval * 2).min(3500) };
                        if moved {
                            changed(bar)
                        }
                    } else {
                        interval = 900;
                        if a.take().is_some() {
                            changed(bar);
                        }
                    }
                    due = Instant::now() + Duration::from_millis(interval);
                }
                pause = due.saturating_duration_since(Instant::now());
                let busy = {
                    let v = f.view.lock().unwrap();
                    if v.target == key && v.stats.busy && v.stats.complete {
                        v.id.clone()
                    } else {
                        None
                    }
                };
                if let Some(name) = busy {
                    if Instant::now() >= sample_due {
                        let reply = locator.as_mut().and_then(|l| l.reply(key.0, reset_live));
                        reset_live = false;
                        let (rate, fast) = stream.feed(
                            reply.as_deref().unwrap_or_default(),
                            clock.elapsed().as_millis() as u64,
                        );
                        *f.live.lock().unwrap() = rate.map(|r| (key, name, r, Instant::now()));
                        let cadence = match reply.as_deref() {
                            None => 2400,
                            Some("") => 900,
                            _ if fast => 300,
                            _ => 550,
                        };
                        sample_due = Instant::now() + Duration::from_millis(cadence);
                    }
                    pause = pause.min(sample_due.saturating_duration_since(Instant::now()));
                }
            }
        });
    }
    thread::spawn(move || {
        let mut target = None;
        let mut router = route::Route::new();
        let (history_tx, history_rx) = history::worker();
        let mut peers = Vec::new();
        let mut summary = quota::Summary::default();
        let mut revision = None;
        let mut tracking = None;
        let mut epoch = 0u64;
        let mut ready = false;
        let mut reader: Option<data::Reader> = None;
        let mut previous = None::<(String, data::Reader)>;
        let mut id = None;
        let mut delay = Duration::from_secs(10);
        let mut last_check = None::<Instant>;

        loop {
            match rx.recv_timeout(delay) {
                Ok(v) => {
                    target = v;
                    for v in rx.try_iter() {
                        target = v
                    }
                    let _ = pos.send(LocateRequest::Target(target));
                    last_check = None;
                    *feed.view.lock().unwrap() = Frame::default();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
            let Some(key) = target else {
                if tracking.take().is_some() {
                    let _ = history_tx.send(None);
                }
                delay = Duration::from_secs(10);
                continue;
            };
            delay = Duration::from_millis(320);
            if last_check.is_none_or(|t| t.elapsed() >= Duration::from_millis(160)) {
                last_check = Some(Instant::now());
                let next = router.current(key.1);
                if id != next {
                    if id.is_some() {
                        let _ = pos.send(LocateRequest::Target(target));
                    }

                    let old = reader.take();
                    if let Some((name, _)) = &previous {
                        if next.as_ref() == Some(name) {
                            reader = previous.take().map(|x| x.1);
                        }
                    }
                    if let (Some(name), Some(old)) = (id.take(), old) {
                        if old.small() {
                            previous = Some((name, old));
                        }
                    }
                    id = next;
                    *feed.live.lock().unwrap() = None;
                    peers = Vec::new();
                    revision = None;
                    ready = false;
                    *feed.view.lock().unwrap() = Frame::default();
                    changed(bar);
                }
            }
            if reader.is_none() {
                revision = None;
                if let Some(ref i) = id {
                    let last_path = route::resolve(i);
                    reader = last_path
                        .as_ref()
                        .and_then(|path| data::Reader::open(path, i).ok());
                    if reader.is_some() {
                        delay = Duration::from_millis(8);
                    }
                }
            } else if let Some(ref mut r) = reader {
                match r.advance(4 * 1024 * 1024) {
                    Ok(true) => delay = Duration::from_millis(3),
                    Ok(false) => {}
                    Err(_) => {
                        reader = None;
                    }
                }
            }
            let mut stats = reader.as_ref().map(|v| v.stats()).unwrap_or_default();
            if tracking != id {
                tracking = id.clone();
                epoch = epoch.wrapping_add(1);
                let _ = history_tx.send(id.clone().map(|id| (epoch, id)));
            }
            while let Ok((ticket, rows)) = history_rx.try_recv() {
                if id.is_some() && ticket == epoch {
                    peers = rows;
                    revision = None;
                    ready = true;
                }
            }
            if let Some(ref r) = reader {
                if stats.complete {
                    let local = r.rows();
                    let rev = (local.len(), local.last().copied());
                    let now = quota::now();
                    if revision != Some(rev) || summary.expired(now) {
                        summary = if ready {
                            quota::compute(local, &peers, now)
                        } else {
                            quota::Summary {
                                note: "正在校准本机样本",
                                ..Default::default()
                            }
                        };
                        revision = Some(rev);
                    }
                    stats.quota = summary.clone();
                }
            }
            let mut out = feed.view.lock().unwrap();
            if out.target != key || out.id != id || out.stats != stats {
                if out.stats.busy != stats.busy
                    || (stats.busy && out.stats.complete != stats.complete)
                {
                    let _ = pos.send(LocateRequest::Target(target));
                }
                *out = Frame {
                    target: key,
                    id: id.clone(),
                    stats,
                };
                changed(bar);
            }
        }
    });
    workers
}

fn sample() -> Stats {
    Stats {
        quota: quota::Summary {
            week: Some(quota::Limit {
                used: 18.,
                reset: quota::now() + 86400 * 3,
            }),
            short: Some(quota::Limit {
                used: 27.,
                reset: quota::now() + 7200,
            }),
            estimate: Some(0.38),
            note: "本周期自动校准",
            marks: 12,
            steps: 38,
        },
        live: None,
        total: Some(547840),
        input: Some(531950),
        cached: Some(457728),
        output: Some(15890),
        last_parts: Some([53010, 46080, 2615]),
        used: Some(55625),
        window: Some(258400),
        turns: Some(12),
        steps: Some(38),
        busy: false,
        model: "gpt-6.3-astra".into(),
        speed: Some(56.92),
        ttft_ms: Some(1670),
        compacts: Some(2),
        complete: true,
    }
}

// Only aggregate diagnostics are exported. Do not log file names, text, titles or IDs.
fn probe(dest: &Path, key: Target, history: bool) -> Option<()> {
    let start = Instant::now();
    let mut route = route::Route::new();
    let id = route.current(key.1)?;
    let path = route::resolve(&id)?;
    let mut reader = data::Reader::open(&path, &id).ok()?;
    let fast = reader.stats();
    let first = start.elapsed().as_micros();
    while reader.advance(4 * 1024 * 1024).ok()? {}
    let s = reader.stats();
    let full = start.elapsed().as_micros();
    let slot = match host::Locator::new()?.locate(key.0, false) {
        Some(Placement::Anchored(slot)) => Some(slot),
        _ => None,
    };
    let others = if history {
        history::History::check(&id)
    } else {
        Vec::new()
    };
    let summary = quota::compute(reader.rows(), &others, quota::now());
    let value = serde_json::json!({"quota":summary.json(),"peer_samples":others.len(),"fast_us":first,"full_us":full,"matched":true,"slot":slot.map(|s|s.width),
 "fast_total":fast.total,"fast_used":fast.used,"total":s.total,"used":s.used,"Window":s.window,"turns":s.turns,"steps":s.steps,"cache":s.cached,"speed":s.speed,"complete":s.complete});
    use std::io::Write;
    let mut file = std::fs::File::create_new(dest).ok()?;
    file.write_all(value.to_string().as_bytes()).ok()
}

fn main() {
    let start = Instant::now();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    let cmd = a.first().and_then(|s| s.to_str()).unwrap_or("");
    if cmd == "--benchmark" && a.len() == 2 {
        let result = host::foreground()
            .or_else(host::find)
            .and_then(|key| measure::run(Path::new(&a[1]), key, start));
        if result.is_none() {
            std::process::exit(3)
        }
        return;
    }
    if matches!(cmd, "--probe" | "--quota-check") && a.len() == 2 {
        if host::foreground()
            .or_else(host::find)
            .and_then(|key| probe(Path::new(&a[1]), key, cmd == "--quota-check"))
            .is_none()
        {
            std::process::exit(2)
        }
        return;
    }
    if a.len() == 1
        && matches!(
            cmd,
            "--follow-status"
                | "--enable-follow"
                | "--disable-follow"
                | "--remove-follow"
                | "--repair-follow"
        )
    {
        let op = match cmd {
            "--follow-status" => follow::Action::Status,
            "--remove-follow" => follow::Action::Remove,
            "--repair-follow" => follow::Action::FirstRun,
            _ => follow::Action::Set(cmd == "--enable-follow"),
        };
        std::process::exit(match follow::configure(op) {
            Ok(false) if op == follow::Action::Status => 3,
            Ok(_) => 0,
            Err(_) => 1,
        });
    }
    if !matches!(cmd, "" | "--exit" | "--demo" | "--floating" | "--follow") || a.len() > 1 {
        std::process::exit(2)
    }
    ui::run(cmd);
}

#[cfg(test)]
mod proof;
