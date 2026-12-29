//! Same-account calibration on a background thread. Cache only numeric quota rows.
//! No titles, paths, IDs, message text, or account identifiers in cached payloads.
use crate::{
    data::Reader,
    quota::{self, Limit, Row},
    route,
};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};
const MAX: usize = 32768;
fn cache_dir(exe: &Path) -> Option<PathBuf> {
    if !exe.is_absolute() {
        return None;
    }
    let dir = exe.parent()?.join("quota-v2");
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() && m.file_attributes() & 0x400 == 0 => Some(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(dir),
        _ => None,
    }
}
fn save(path: &Path, stamp: u64, rows: &[Row]) -> Option<()> {
    if rows.len() > MAX {
        return None;
    }
    fs::create_dir_all(path.parent()?).ok()?;
    let mut b = Vec::with_capacity(16 + 64 * rows.len());
    b.extend(stamp.to_le_bytes());
    for r in rows {
        for x in [
            r.ms as u64,
            r.plan,
            r.week.used.to_bits(),
            r.week.reset as u64,
            r.short.used.to_bits(),
            r.short.reset as u64,
            r.weight.to_bits(),
            r.steps as u64 | ((r.unknown as u64) << 32),
        ] {
            b.extend(x.to_le_bytes())
        }
    }
    b.extend(quota::key(&b).to_le_bytes());
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp).ok()?;
    let ok = f.write_all(&b).is_ok();
    drop(f);
    if ok && fs::rename(&tmp, path).is_ok() {
        return Some(());
    }
    let _ = fs::remove_file(tmp);
    None
}
fn load(path: &Path, stamp: u64) -> Option<Vec<Row>> {
    let mut b = Vec::new();
    fs::File::open(path)
        .ok()?
        .take((64 * MAX + 17) as u64)
        .read_to_end(&mut b)
        .ok()?;
    let num = |p: &[u8]| u64::from_le_bytes(p[..8].try_into().unwrap());
    if b.len() % 64 != 16
        || num(&b) != stamp
        || num(&b[b.len() - 8..]) != quota::key(&b[..b.len() - 8])
    {
        return None;
    }
    let mut rows = Vec::with_capacity(b.len() / 64);
    for r in b[8..b.len() - 8].as_chunks::<64>().0 {
        let row = Row {
            ms: num(r) as i64,
            plan: num(&r[8..]),
            week: Limit {
                used: f64::from_bits(num(&r[16..])),
                reset: num(&r[24..]) as i64,
            },
            short: Limit {
                used: f64::from_bits(num(&r[32..])),
                reset: num(&r[40..]) as i64,
            },
            weight: f64::from_bits(num(&r[48..])),
            steps: num(&r[56..]) as u32,
            unknown: r[60] != 0,
        };
        if !row.weight.is_finite()
            || row.weight < 0.
            || row.steps > 100000
            || [row.week, row.short].iter().any(|x| {
                !(0.0..=100.).contains(&x.used)
                    || x.reset < 0
                    || x.reset > quota::now() + quota::WEEK + 180
            })
        {
            return None;
        }
        rows.push(row)
    }
    Some(rows)
}
#[derive(Default)]
struct Entry {
    stamp: u64,
    rows: Vec<Row>,
    reader: Option<Reader>,
}
#[derive(Default)]
pub struct History {
    entries: HashMap<PathBuf, Entry>,
}
impl History {
    fn refresh(&mut self, id: &str, slow: bool) -> Option<Vec<Row>> {
        let paths = route::peers(id).unwrap_or_default();
        let cache_root = if crate::follow::temporary() {
            None
        } else {
            std::env::current_exe().ok().and_then(|p| cache_dir(&p))
        };
        let mut next = HashMap::new();
        let mut count = 0;
        let mut changed = false;
        for (i, (peer, path)) in paths.into_iter().enumerate() {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let stamp = quota::key((
                &peer,
                &path,
                meta.len(),
                meta.created().ok(),
                meta.modified().ok(),
            ));
            let mut entry = self.entries.remove(&path).unwrap_or_default();
            if entry.stamp != stamp {
                changed = true;
                let cache = cache_root
                    .as_ref()
                    .map(|d| d.join(format!("cpu-{:016x}.bin", quota::key(&path))));
                if let Some(rows) = cache.as_ref().and_then(|p| load(p, stamp)) {
                    entry.rows = rows;
                    entry.reader = None;
                } else {
                    let mut reader = if let Some(reader) = entry.reader.take() {
                        reader
                    } else {
                        let Ok(r) = Reader::open(&path, &peer) else {
                            continue;
                        };
                        r
                    };
                    loop {
                        match reader.advance(4 * 1024 * 1024) {
                            Ok(true) => {
                                if slow {
                                    thread::sleep(Duration::from_millis(5))
                                }
                            }
                            Ok(false) => {
                                entry.rows = reader.take_rows();
                                entry.stamp = stamp;
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    if entry.stamp != stamp {
                        continue;
                    }
                    if let Some(p) = cache {
                        let _ = save(&p, stamp, &entry.rows);
                    }
                    if i < 2 && reader.small() && !entry.rows.is_empty() {
                        reader.restore_rows(std::mem::take(&mut entry.rows));
                        entry.reader = Some(reader)
                    }
                }
                entry.stamp = stamp;
            }
            count += entry
                .reader
                .as_ref()
                .map_or(entry.rows.len(), |r| r.rows().len());
            next.insert(path, entry);
            if count >= MAX {
                break;
            }
        }
        changed |= !self.entries.is_empty();
        self.entries = next;
        changed.then(|| self.all())
    }
    fn all(&self) -> Vec<Row> {
        let mut out = Vec::new();
        for entry in self.entries.values() {
            let rows = entry
                .reader
                .as_ref()
                .map_or(entry.rows.as_slice(), Reader::rows);
            out.extend_from_slice(&rows[rows.len().saturating_sub(MAX)..]);
        }
        out.sort_by_key(|r| r.ms);
        // A,B,A can be a late notification from A. Keep the evidence for
        // Deadlines and trim by time, independent of hash map iteration order.
        out.drain(..out.len().saturating_sub(MAX));
        out
    }
    pub fn check(id: &str) -> Vec<Row> {
        Self::default().refresh(id, false).unwrap_or_default()
    }
}
type Request = Option<(u64, String)>;
pub type Message = (u64, Vec<Row>);
pub fn worker() -> (mpsc::Sender<Request>, mpsc::Receiver<Message>) {
    let (send, rx) = mpsc::channel::<Request>();
    let (tx, recv) = mpsc::channel();
    thread::spawn(move || {
        let mut history = History::default();
        let mut active = None;
        loop {
            let mut switched = false;
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(id) => {
                    active = id;
                    for id in rx.try_iter() {
                        active = id
                    }
                    switched = true;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
            if let Some((epoch, ref id)) = active {
                let update = history.refresh(id, true);
                if (switched || update.is_some())
                    && tx
                        .send((epoch, update.unwrap_or_else(|| history.all())))
                        .is_err()
                {
                    return;
                }
            }
        }
    });
    (send, recv)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_follows_executable_and_rejects_blocked_directory() {
        let exe = std::env::temp_dir()
            .join(format!("cpu-cache-{}-{}", std::process::id(), quota::now()))
            .join("中文 目录")
            .join("bar.exe");
        let root = exe.parent().unwrap();
        let dir = cache_dir(&exe).unwrap();
        assert_eq!(dir, root.join("quota-v2"));
        assert!(cache_dir(Path::new("relative.exe")).is_none());
        let cache = dir.join("cpu-0123456789abcdef.bin");
        save(&cache, 42, &[]).unwrap();
        assert_eq!(load(&cache, 42).unwrap().len(), 0);
        fs::remove_file(cache).unwrap();
        fs::remove_dir(&dir).unwrap();
        assert!(!dir.exists());
        fs::write(&dir, b"blocked").unwrap();
        assert!(cache_dir(&exe).is_none());
        fs::remove_file(dir).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(root.parent().unwrap()).unwrap();
    }
    #[test]
    fn peer_history_does_not_revive_delayed_week() {
        let mut h = History::default();
        let row = |ms, reset| Row {
            ms,
            week: Limit { used: 1., reset },
            ..Default::default()
        };
        h.entries.insert(
            "a".into(),
            Entry {
                rows: vec![row(1000, 800), row(3000, 800)],
                ..Default::default()
            },
        );
        h.entries.insert(
            "b".into(),
            Entry {
                rows: vec![row(2000, 1200)],
                ..Default::default()
            },
        );
        assert_eq!(quota::compute(&[], &h.all(), 4).week.unwrap().reset, 1200);
    }
    #[test]
    fn corrupted_or_outdated_cache_is_ignored() {
        let file = std::env::temp_dir().join(format!(
            "alpha2-{}-{}.bin",
            std::process::id(),
            quota::now()
        ));
        let rows = [Row {
            ms: 500000,
            plan: 3,
            weight: 123.5,
            steps: 4,
            week: Limit {
                used: 3.,
                reset: 8000,
            },
            ..Default::default()
        }];
        save(&file, 20, &rows).unwrap();
        assert_eq!(load(&file, 20).as_deref(), Some(rows.as_slice()));
        assert!(load(&file, 21).is_none());
        fs::write(&file, b"bad").unwrap();
        assert!(load(&file, 20).is_none());
        save(&file, 22, &rows).unwrap();
        let mut body = fs::read(&file).unwrap();
        body[30] ^= 1;
        fs::write(&file, &body).unwrap();
        assert!(load(&file, 22).is_none());
        fs::remove_file(file).unwrap();
    }
}
