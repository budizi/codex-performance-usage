//! Local opt-in diagnostics. Run the real workers and GDI paint path into a memory DC.
//! Never activate a host, attach a visible window, or save rendered pixels.
use super::*;
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::{ProcessStatus::*, Threading::*},
};

fn sample() -> (u64, usize, usize, usize, u32) {
    unsafe {
        let h = GetCurrentProcess();
        let mut m: PROCESS_MEMORY_COUNTERS_EX2 = zeroed();
        m.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let mut times: [FILETIME; 4] = zeroed();
        let [a, b, c, d] = &mut times;
        if K32GetProcessMemoryInfo(h, (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(), m.cb)
            == 0
            || GetProcessTimes(h, a, b, c, d) == 0
        {
            std::process::exit(4)
        }
        let ticks = |t: &FILETIME| ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64;
        (
            ticks(c) + ticks(d),
            m.PrivateWorkingSetSize,
            m.WorkingSetSize,
            m.PeakWorkingSetSize,
            GetGuiResources(h, 0),
        )
    }
}
pub fn run(dest: &Path, key: Target, start: Instant) -> Option<()> {
    use std::io::Write;
    let feed = Arc::new(Feed::default());
    let tx = start_workers(0, feed.clone(), false);
    tx.target.send(Some(key)).ok()?;
    let mut first = None;
    let mut replay = None;
    let mut watch = None::<(Duration, u64, i32, i32)>;
    let mut max_private = 0;
    let mut cards = 0;
    let mut last = None;
    let mut id = None;
    let mut updates = 0;
    let mut draws = 0;
    let mut bounds = None;
    let mut calibrated = None;
    loop {
        let now = start.elapsed();
        if now > Duration::from_secs(50) {
            return None;
        }
        let frame = feed.view.lock().unwrap().clone();
        let anchor = *feed.anchor.lock().unwrap();
        if frame.target != key || frame.stats.total.is_none() || anchor.is_none() {
            thread::sleep(Duration::from_millis(4));
            continue;
        }
        if id.is_none() {
            id = frame.id.clone();
        }
        if id != frame.id {
            return None;
        }
        let (_, Placement::Anchored(slot), at) = anchor? else {
            return None;
        };
        if at.elapsed() > Duration::from_secs(6) {
            return None;
        }
        let mut s = frame.stats;
        if s.quota.estimate.is_some() && calibrated.is_none() {
            calibrated = Some(now.as_micros());
        }
        if s.busy {
            if let Some((target, name, rate, at)) = feed.live.lock().unwrap().as_ref() {
                if *target == key
                    && Some(name) == id.as_ref()
                    && at.elapsed() < Duration::from_millis(1400)
                {
                    s.live = Some(*rate)
                }
            }
        }
        if s.complete && replay.is_none() {
            replay = Some(now.as_micros());
        }
        let changed = last.as_ref() != Some(&s);
        let size = (slot.dpi, slot.width);
        let redraw = bounds != Some(size)
            || changed
                && last
                    .as_ref()
                    .is_none_or(|prev| paint::bar_changed(prev, &s, slot.dpi, slot.width));
        bounds = Some(size);
        if changed {
            updates += 1;
        }
        if redraw || cards < 3 {
            unsafe {
                let dc = GetDC(null_mut());
                let mem = CreateCompatibleDC(dc);
                let (w, h, _) = paint::size(&s, slot.dpi, slot.width);
                let (cw, ch) = paint::detail_size(slot.dpi, 1);
                let bmp = CreateCompatibleBitmap(dc, w.max(cw), h.max(ch));
                if bmp.is_null() || mem.is_null() {
                    return None;
                }
                let old = SelectObject(mem, bmp);
                if redraw {
                    let _frame = layer::Layer::render(&paint::Bar {
                        stats: &s,
                        dpi: slot.dpi,
                        width: w,
                        dark: true,
                        hover: -1,
                        selected: -1,
                    })?;
                    GdiFlush();
                    if first.is_none() {
                        first = Some(start.elapsed().as_micros());
                    }
                    draws += 1;
                }
                if cards < 3 && s.complete {
                    paint::detail(mem, &s, slot.dpi, true, cards);
                    GdiFlush();
                    cards += 1;
                }
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
                ReleaseDC(null_mut(), dc);
            }
        }
        if changed {
            last = Some(s);
        }
        let (cpu, private, ws, peak, gdi) = sample();
        max_private = max_private.max(private);
        if let Some((t, base, initial_updates, initial_draws)) = watch {
            let seconds = (now - t).as_secs_f64();
            if seconds >= 30.0 {
                let report = serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"first_paint_us":first,
         "estimate_at_us":calibrated,"full_at_us":replay,"private_ws_bytes":private,"working_set_bytes":ws,"peak_ws_bytes":peak,
         "sampled_peak_private_bytes":max_private,"gdi":gdi,"details":cards,"updates":updates-initial_updates,"bar_redraws":draws-initial_draws,
         "seconds":seconds,"cpu_pct_one_core":(cpu-base) as f64/100000.0/seconds,"slot_width":slot.width});
                let mut out = std::fs::File::create_new(dest).ok()?;
                out.write_all(report.to_string().as_bytes()).ok()?;
                return Some(());
            }
        } else if cards == 3 && now.as_secs() >= 3 {
            watch = Some((now, cpu, updates, draws));
        }
        thread::sleep(Duration::from_millis(if cards == 3 { 200 } else { 25 }));
    }
}
