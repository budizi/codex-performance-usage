use crate::model::Stats;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const LINE_LIMIT: usize = 16 * 1024 * 1024;
const TAIL_SIZES: [u64; 3] = [64 * 1024, 128 * 1024, 256 * 1024];
const READ_CHUNK: usize = 64 * 1024;
const BUSY_NANOS: i64 = 10 * 60 * 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Usage {
    input: u64,
    cached: u64,
    output: u64,
    thought: u64,
    total: u64,
    has_input: bool,
    has_output: bool,
    has_cache: bool,
    has_thought: bool,
    has_total: bool,
}

impl Usage {
    fn zero() -> Self {
        Usage {
            input: 0,
            cached: 0,
            output: 0,
            thought: 0,
            total: 0,
            has_input: true,
            has_output: true,
            has_cache: true,
            has_thought: true,
            has_total: true,
        }
    }

    fn read(v: &Value) -> Self {
        let raw_input = int_field(v, "input_tokens", -1);
        let raw_cached = int_field(v, "cached_input_tokens", -1);
        let raw_output = int_field(v, "output_tokens", -1);
        let raw_thought = int_field(v, "reasoning_output_tokens", -1);
        let mut raw_total = int_field(v, "total_tokens", -1);
        let mut has_total = raw_total >= 0;
        if raw_total < 0 && raw_input >= 0 && raw_output >= 0 {
            if let Some(sum) = raw_input.checked_add(raw_output) {
                raw_total = sum;
                has_total = true;
            }
        }
        Usage {
            input: raw_input.max(0) as u64,
            cached: raw_cached.max(0) as u64,
            output: raw_output.max(0) as u64,
            thought: raw_thought.max(0) as u64,
            total: raw_total.max(0) as u64,
            has_input: raw_input >= 0,
            has_output: raw_output >= 0,
            has_cache: raw_input >= 0 && raw_cached >= 0 && raw_cached <= raw_input,
            has_thought: raw_thought >= 0 && raw_thought <= raw_output,
            has_total,
        }
    }

    fn add(self, other: Usage) -> Usage {
        Usage {
            input: self.input.saturating_add(other.input),
            cached: self.cached.saturating_add(other.cached),
            output: self.output.saturating_add(other.output),
            thought: self.thought.saturating_add(other.thought),
            total: self.total.saturating_add(other.total),
            has_input: self.has_input && other.has_input,
            has_output: self.has_output && other.has_output,
            has_cache: self.has_cache && other.has_cache,
            has_thought: self.has_thought && other.has_thought,
            has_total: self.has_total && other.has_total,
        }
    }

    fn parts(self) -> Option<[u64; 3]> {
        (self.has_input && self.has_cache && self.has_output).then_some([
            self.input,
            self.cached,
            self.output,
        ])
    }
    fn known_total(self) -> Option<u64> {
        if self.has_total {
            Some(self.total)
        } else {
            None
        }
    }
}

struct Call {
    at: i64,
    turn: String,
    model: String,
    response: String,
    usage: Usage,
}

struct State {
    ledger: crate::quota::Ledger,
    id: String,
    history_start: u64,
    modern: bool,
    total: Usage,
    calls_count: u64,
    seen: HashSet<String>,
    cumulative: bool,
    latest_index: i64,
    latest_reading_turn: String,
    latest_at: i64,
    compacted_at: i64,
    latest_used: Option<u64>,
    last_parts: Option<[u64; 3]>,
    latest_model: String,
    last_call_turn: String,
    last_call_usage: Usage,
    profiles: HashMap<String, String>,
    active_profile: Option<String>,
    observed_turns: HashSet<String>,
    latest_turn: String,
    latest_turn_at: i64,
    turn: String,
    started: Option<i64>,
    last_ts: Option<i64>,
    window: Option<u64>,
    window_at: i64,
    completed: HashSet<String>,
    turns_count: u64,
    ttft_sum: u64,
    ttft_count: u64,
    compacts: u64,
    has_message: bool,
    last_msg_end: i64,
    msg_speed: Option<f64>,
}

impl State {
    fn new(id: &str, history_start: u64) -> Self {
        State {
            ledger: Default::default(),
            id: id.to_string(),
            history_start,
            modern: false,
            total: Usage::zero(),
            calls_count: 0,
            seen: HashSet::new(),
            cumulative: false,
            latest_index: -1,
            latest_reading_turn: String::new(),
            latest_at: 0,
            compacted_at: i64::MIN,
            latest_used: None,
            last_parts: None,
            latest_model: String::new(),
            last_call_turn: String::new(),
            last_call_usage: Usage::default(),
            profiles: HashMap::new(),
            active_profile: None,
            observed_turns: HashSet::new(),
            latest_turn: String::new(),
            latest_turn_at: i64::MIN,
            turn: String::new(),
            started: None,
            last_ts: None,
            window: None,
            window_at: i64::MIN,
            completed: HashSet::new(),
            turns_count: 0,
            ttft_sum: 0,
            ttft_count: 0,
            compacts: 0,
            has_message: false,
            last_msg_end: 0,
            msg_speed: None,
        }
    }

    fn observe_turn(&mut self, id: &str, at: i64) {
        if id.is_empty() || !self.observed_turns.insert(id.to_string()) {
            return;
        }
        if at < self.latest_turn_at {
            return;
        }
        self.latest_turn = id.to_string();
        self.latest_turn_at = at;
    }

    fn touch(&mut self, at: i64) {
        if self.last_ts.is_none_or(|last| at > last) {
            self.last_ts = Some(at);
        }
    }

    fn add_call(&mut self, mut c: Call, thread: Usage, first_modern: bool) {
        if !c.response.is_empty() && !self.seen.insert(c.response.clone()) {
            return;
        }
        let owner = if c.turn.is_empty() {
            self.turn.clone()
        } else {
            c.turn.clone()
        };
        c.turn = owner.clone();
        self.observe_turn(&owner, c.at);
        let newer = self.latest_index < 0 || c.at >= self.latest_at;
        let current = c.at >= self.compacted_at
            && if owner.is_empty() {
                newer
            } else {
                owner == self.latest_turn && (owner != self.latest_reading_turn || newer)
            };
        if current && !self.turn.is_empty() && c.turn == self.turn {
            self.active_profile = Some(c.model.clone());
        }
        if first_modern
            && self.calls_count > 0
            && !c.turn.is_empty()
            && self.last_call_turn == c.turn
            && thread.total > 0
            && thread.total == self.total.total
            && c.usage.has_input
            && c.usage.has_output
            && self.last_call_usage == c.usage
        {
            self.last_call_turn = c.turn.clone();
            self.last_call_usage = c.usage;
            // A duplicate in the newer log format is still the original
            // request, even if its notification arrived after compaction.
            if current
                && self.latest_at >= self.compacted_at
                && self.latest_index == self.calls_count as i64 - 1
            {
                self.latest_at = c.at;
                self.latest_used = c.usage.known_total();
                self.last_parts = (c.usage.has_input && c.usage.has_cache && c.usage.has_output)
                    .then_some([c.usage.input, c.usage.cached, c.usage.output]);
                self.latest_model = c.model.clone();
            }
            return;
        }
        if current {
            self.latest_index = self.calls_count as i64;
            self.latest_reading_turn = owner.clone();
            self.latest_at = c.at;
            self.latest_used = c.usage.known_total();
            self.last_parts = (c.usage.has_input && c.usage.has_cache && c.usage.has_output)
                .then_some([c.usage.input, c.usage.cached, c.usage.output]);
            self.latest_model = c.model.clone();
        }
        self.calls_count += 1;
        self.last_call_turn = c.turn.clone();
        self.last_call_usage = c.usage;
        if thread.total == 0 {
            self.total = self.total.add(c.usage);
        } else if current || thread.total > self.total.total {
            self.cumulative = true;
            self.total = thread;
        }
    }

    fn consume(&mut self, root: &Value, ordinal: u64, allow_meta: bool) {
        let null = Value::Null;
        let kind = str_field(root, "type");
        let p = root.get("payload").unwrap_or(&null);
        if kind == "session_meta" {
            if allow_meta && ordinal == 0 && str_field(p, "id") == self.id.as_str() {
                let start = int_field(p, "subagent_history_start_ordinal", 0);
                self.history_start = if start > 0 { start as u64 } else { 0 };
            }
            return;
        }
        let at = match root
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_time)
        {
            Some(at) => at,
            None => return,
        };
        let thread_id = str_field(p, "thread_id");
        if !thread_id.is_empty() && thread_id != self.id.as_str() {
            return;
        }
        if kind == "turn_context" {
            let id = str_field(p, "turn_id");
            let model = str_field(p, "model").to_string();
            self.observe_turn(id, at);
            if !id.is_empty() {
                self.profiles.insert(id.to_string(), model.clone());
            }
            if id.is_empty() || id == self.turn.as_str() {
                self.active_profile = Some(model);
            }
            return;
        }
        if kind == "compacted" {
            self.compacts += 1;
            // The next request establishes the post-compaction size. Counters
            // for the whole conversation and the quota ledger remain intact.
            self.compacted_at = self.compacted_at.max(at);
            if at >= self.latest_at {
                self.latest_used = None;
                self.last_parts = None;
            }
            return;
        }
        if kind == "token_usage_record" {
            let key = str_field(p, "response_id");
            let id = str_field(p, "turn_id");
            let name = str_field(p, "model");
            let context = self.profiles.get(id).cloned().unwrap_or_default();
            let model = if name.is_empty() {
                context
            } else {
                name.to_string()
            };
            let usage = Usage::read(p.get("usage").unwrap_or(&null));
            let thread = Usage::read(p.get("thread_token_usage").unwrap_or(&null));
            // A newly introduced or malformed shape must not switch off
            // the legacy token_count reader or erase a valid aggregate.
            if !usage.has_total && !usage.has_input && !usage.has_output && !thread.has_total {
                return;
            }
            let call = Call {
                at,
                turn: id.to_string(),
                model,
                response: key.to_string(),
                usage,
            };
            let count = self.calls_count;
            self.add_call(call, thread, !self.modern);
            if self.calls_count != count {
                self.ledger.price(
                    at,
                    if name.is_empty() {
                        self.profiles.get(id).map(String::as_str).unwrap_or("")
                    } else {
                        name
                    },
                    str_field(p, "service_tier"),
                    usage.parts(),
                );
            }
            self.modern = true;
            self.touch(at);
            return;
        }
        if kind != "event_msg" {
            return;
        }
        self.touch(at);
        let event_turn = str_field(p, "turn_id");
        let event_type = str_field(p, "type");
        if self.started.is_none() && event_type == "token_count" {
            self.observe_turn(event_turn, at);
        }
        let current_turn = if self.started.is_some() {
            self.turn.clone()
        } else {
            self.latest_turn.clone()
        };
        let same_turn = event_turn.is_empty() || event_turn == current_turn.as_str();
        match event_type {
            "task_started" => {
                if self.started.is_some()
                    && !event_turn.is_empty()
                    && event_turn == self.turn.as_str()
                {
                    return;
                }
                self.observe_turn(event_turn, at);
                if at < self.latest_turn_at
                    || (!event_turn.is_empty()
                        && (self.latest_turn.as_str() != event_turn
                            || self.completed.contains(event_turn)))
                {
                    return;
                }
                self.started = Some(at);
                self.turn = event_turn.to_string();
                self.active_profile = self.profiles.get(&self.turn).cloned();
                if let Some(w) = int_opt(p, "model_context_window") {
                    let next = (w > 0).then_some(w as u64);
                    if self.window != next && at > self.latest_at {
                        // Don't divide a previous model's usage by a new capacity.
                        self.latest_used = None;
                        self.last_parts = None;
                    }
                    self.window = next;
                }
                self.window_at = at;
            }
            "item_completed" => {
                if !same_turn || self.started.is_some_and(|start| at < start) {
                    return;
                }
                let item = p.get("item").unwrap_or(&null);
                if str_field(item, "type") == "AgentMessage" {
                    let count = int_opt(p, "content_token_count")
                        .or_else(|| int_opt(item, "content_token_count"))
                        .unwrap_or(0);
                    let start_ms = int_field(p, "started_at_ms", 0);
                    let end_ms = int_field(p, "completed_at_ms", 0);
                    if count >= 16
                        && start_ms > 0
                        && end_ms.saturating_sub(start_ms) >= 200
                        && (!self.has_message || end_ms > self.last_msg_end)
                    {
                        let duration = end_ms - start_ms;
                        self.has_message = true;
                        self.last_msg_end = end_ms;
                        self.msg_speed = Some(1000.0 * count as f64 / duration as f64);
                    }
                }
            }
            "task_complete" => {
                if let Some(start) = self.started {
                    if event_turn == self.turn.as_str() && at >= start {
                        if !self.turn.is_empty() {
                            self.completed.insert(self.turn.clone());
                        }
                        let duration = int_field(p, "duration_ms", -1);
                        let ttft = int_field(p, "time_to_first_token_ms", -1);
                        self.turns_count += 1;
                        if duration >= 0 && ttft >= 0 {
                            self.ttft_sum = self.ttft_sum.saturating_add(ttft as u64);
                            self.ttft_count += 1;
                        }
                        self.started = None;
                    }
                }
            }
            "turn_aborted" | "task_aborted" => {
                if same_turn && self.started.is_some_and(|start| at >= start) {
                    self.started = None;
                }
            }
            "token_count" => {
                let info = p.get("info").unwrap_or(&null);
                let size = int_field(info, "model_context_window", -1);
                if same_turn && at >= self.window_at && at >= self.compacted_at && size > 0 {
                    self.window = Some(size as u64);
                    self.window_at = at;
                }
                let thread = Usage::read(info.get("total_token_usage").unwrap_or(&null));
                let has_last = matches!(info.get("last_token_usage"), Some(Value::Object(_)));
                if !self.modern && thread.total > self.total.total && has_last {
                    let owner = if event_turn.is_empty() {
                        current_turn
                    } else {
                        event_turn.to_string()
                    };
                    let context = if owner == self.turn {
                        self.active_profile.clone()
                    } else {
                        self.profiles.get(&owner).cloned()
                    };
                    let model = context.unwrap_or_default();
                    let last = Usage::read(info.get("last_token_usage").unwrap_or(&null));
                    let call = Call {
                        at,
                        turn: owner,
                        model,
                        response: String::new(),
                        usage: last,
                    };
                    self.ledger.price(at, &call.model, "", last.parts());
                    self.add_call(call, thread, false);
                }
                self.ledger.observe(at, &p["rate_limits"]);
            }
            _ => {}
        }
    }

    fn model(&self) -> String {
        if self.started.is_some() {
            self.active_profile.clone().unwrap_or_default()
        } else {
            self.latest_model.clone()
        }
    }

    fn speed(&self) -> Option<f64> {
        self.msg_speed
    }
    fn busy(&self, now: i64) -> bool {
        self.started.is_some()
            && self
                .last_ts
                .is_some_and(|last| now.saturating_sub(last) < BUSY_NANOS)
    }
}

#[derive(Clone, Default)]
struct Quick {
    total: Option<u64>,
    input: Option<u64>,
    cached: Option<u64>,
    output: Option<u64>,
    used: Option<u64>,
    window: Option<u64>,
    model: String,
    busy: bool,
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn int_field(v: &Value, key: &str, fallback: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(fallback)
}

fn int_opt(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn digits(b: &[u8], start: usize, n: usize) -> Option<i64> {
    let mut value = 0i64;
    for i in start..start + n {
        let c = *b.get(i)?;
        if !c.is_ascii_digit() {
            return None;
        }
        value = value * 10 + (c - b'0') as i64;
    }
    Some(value)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn parse_time(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 20 {
        return None;
    }
    let year = digits(b, 0, 4)?;
    if b[4] != b'-' {
        return None;
    }
    let month = digits(b, 5, 2)?;
    if b[7] != b'-' {
        return None;
    }
    let day = digits(b, 8, 2)?;
    if !(b[10] == b'T' || b[10] == b't' || b[10] == b' ') {
        return None;
    }
    let hour = digits(b, 11, 2)?;
    if b[13] != b':' {
        return None;
    }
    let minute = digits(b, 14, 2)?;
    if b[16] != b':' {
        return None;
    }
    let second = digits(b, 17, 2)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut i = 19usize;
    let mut nanos = 0i64;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let mut count = 0i64;
        while i < b.len() && b[i].is_ascii_digit() {
            if count < 9 {
                nanos = nanos * 10 + (b[i] - b'0') as i64;
                count += 1;
            }
            i += 1;
        }
        if count == 0 {
            return None;
        }
        while count < 9 {
            nanos *= 10;
            count += 1;
        }
    }
    if i >= b.len() {
        return None;
    }
    let offset_secs = match b[i] {
        b'Z' | b'z' => {
            i += 1;
            0i64
        }
        b'+' | b'-' => {
            let sign = if b[i] == b'+' { 1i64 } else { -1i64 };
            i += 1;
            let oh = digits(b, i, 2)?;
            i += 2;
            if i < b.len() && b[i] == b':' {
                i += 1;
            }
            let om = digits(b, i, 2)?;
            i += 2;
            if oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };
    if i != b.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86400 + hour * 3600 + minute * 60 + second - offset_secs;
    secs.checked_mul(1_000_000_000)?.checked_add(nanos)
}

fn strip_bom(line: &[u8]) -> &[u8] {
    if line.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &line[3..]
    } else {
        line
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && hay.len() >= needle.len()
        && hay.windows(needle.len()).any(|w| w == needle)
}

fn heavy(line: &[u8]) -> bool {
    if line.len() < 100 {
        return false;
    }
    let head = &line[..100];
    contains(head, b"\"type\":\"response_item\"") || contains(head, b"\"type\":\"world_state\"")
}

fn consume_line(state: &mut State, bytes: &[u8], ordinal: u64, allow_meta: bool) {
    let content = strip_bom(bytes).trim_ascii_start();
    if content.is_empty() || content[0] != b'{' || heavy(content) {
        return;
    }
    let root: Value = match serde_json::from_slice(content) {
        Ok(value) => value,
        Err(_) => return,
    };
    state.consume(&root, ordinal, allow_meta);
}

fn quick_from(state: &State, now: i64) -> Quick {
    let has = state.calls_count > 0;
    Quick {
        total: if has && state.total.has_total {
            Some(state.total.total)
        } else {
            None
        },
        input: if has && state.total.has_input {
            Some(state.total.input)
        } else {
            None
        },
        cached: if has && state.total.has_cache {
            Some(state.total.cached)
        } else {
            None
        },
        output: if has && state.total.has_output {
            Some(state.total.output)
        } else {
            None
        },
        used: state.latest_used,
        window: state.window,
        model: state.model(),
        busy: state.busy(now),
    }
}

fn scan_tail(file: &mut File, start: u64, len: u64, id: &str, now: i64) -> io::Result<Quick> {
    let start = start.min(len);
    let want = (len - start) as usize;
    let mut data = vec![0u8; want];
    file.seek(SeekFrom::Start(start))?;
    let mut filled = 0usize;
    while filled < want {
        let n = file.read(&mut data[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    data.truncate(filled);
    let mut state = State::new(id, 0);
    if start > 0 {
        if let Some(i) = data.iter().position(|&b| b == b'\n') {
            let mut pos = i + 1;
            let mut ord = 1u64;
            while let Some(rel) = data[pos..].iter().position(|&b| b == b'\n') {
                let end = pos + rel;
                if !(ord > 0 && ord < state.history_start) {
                    consume_line(&mut state, &data[pos..end], ord, false);
                }
                ord += 1;
                pos = end + 1;
            }
        }
    } else {
        let mut pos = 0usize;
        let mut ord = 0u64;
        while let Some(rel) = data[pos..].iter().position(|&b| b == b'\n') {
            let end = pos + rel;
            if !(ord > 0 && ord < state.history_start) {
                consume_line(&mut state, &data[pos..end], ord, true);
            }
            ord += 1;
            pos = end + 1;
        }
    }
    if start > 0 && !state.cumulative {
        return Ok(Quick::default());
    }
    Ok(quick_from(&state, now))
}

pub struct Reader {
    id: String,
    file: File,
    history_start: u64,
    quick: Quick,
    state: State,
    ordinal: u64,
    path: std::path::PathBuf,
    created: Option<std::time::SystemTime>,
    modified: Option<std::time::SystemTime>,
    read_pos: u64,
    pending: Vec<u8>,
    dropping: bool,

    full_ever: bool,
    caught_up: bool,
}

fn read_first_line(file: &mut File) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut first = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if let Some(i) = buf[..n].iter().position(|&b| b == b'\n') {
            first.extend_from_slice(&buf[..i]);
            break;
        }
        first.extend_from_slice(&buf[..n]);
        if first.len() > LINE_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "session_meta line too long",
            ));
        }
    }
    if first.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing session_meta",
        ));
    }
    Ok(first)
}

impl Reader {
    // Keep at most one additional small, fully parsed session for rapid A–B–A switches.
    pub fn rows(&self) -> &[crate::quota::Row] {
        &self.state.ledger.rows
    }
    pub fn restore_rows(&mut self, rows: Vec<crate::quota::Row>) {
        self.state.ledger.rows = rows
    }
    pub fn take_rows(&mut self) -> Vec<crate::quota::Row> {
        std::mem::take(&mut self.state.ledger.rows)
    }
    pub fn small(&self) -> bool {
        self.caught_up
            && self.pending.is_empty()
            && self.read_pos <= 16 * 1024 * 1024
            && self.ordinal < 10000
    }
    pub fn open(path: &Path, id: &str) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let first = read_first_line(&mut file)?;
        let content = strip_bom(&first);
        let root: Value = serde_json::from_slice(content)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid session_meta line"))?;
        if root.get("type").and_then(Value::as_str) != Some("session_meta") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "first line is not session_meta",
            ));
        }
        let null = Value::Null;
        let payload = root.get("payload").unwrap_or(&null);
        if payload.get("id").and_then(Value::as_str) != Some(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "session_meta id mismatch",
            ));
        }
        let meta_start = int_field(payload, "subagent_history_start_ordinal", 0);
        let history_start = if meta_start > 0 { meta_start as u64 } else { 0 };
        let now = now_ns();
        let len = file.metadata()?.len();
        let mut quick = Quick::default();
        for &size in &TAIL_SIZES {
            let start = len.saturating_sub(size);
            if history_start > 0 && start > 0 {
                continue;
            }
            quick = scan_tail(&mut file, start, len, id, now)?;
            let done = quick.total.is_some()
                && quick.used.is_some()
                && quick.window.is_some()
                && !quick.model.is_empty();
            if done || start == 0 {
                break;
            }
        }
        let meta = file.metadata()?;
        file.rewind()?;
        Ok(Reader {
            id: id.to_string(),
            file,
            history_start,
            quick,
            state: State::new(id, history_start),
            ordinal: 0,
            path: path.to_owned(),
            created: meta.created().ok(),
            modified: meta.modified().ok(),
            read_pos: 0,
            pending: Vec::new(),
            dropping: false,

            full_ever: false,
            caught_up: false,
        })
    }

    fn live_stats(&self, now: i64, complete: bool) -> Stats {
        let s = &self.state;
        let has = s.calls_count > 0;
        Stats {
            total: if has && s.total.has_total {
                Some(s.total.total)
            } else {
                None
            },
            input: if has && s.total.has_input {
                Some(s.total.input)
            } else {
                None
            },
            cached: if has && s.total.has_cache {
                Some(s.total.cached)
            } else {
                None
            },
            output: if has && s.total.has_output {
                Some(s.total.output)
            } else {
                None
            },
            last_parts: s.last_parts,
            used: s.latest_used,
            window: s.window,
            turns: Some(s.turns_count + u64::from(s.busy(now))),
            steps: Some(s.calls_count),
            busy: s.busy(now),
            model: s.model(),
            speed: s.speed(),
            ttft_ms: s.ttft_sum.checked_div(s.ttft_count),
            compacts: Some(s.compacts),
            complete,
            ..Default::default()
        }
    }

    fn provisional_stats(&self, _now: i64) -> Stats {
        Stats {
            total: self.quick.total,
            input: self.quick.input,
            cached: self.quick.cached,
            output: self.quick.output,
            used: self.quick.used,
            window: self.quick.window,
            model: self.quick.model.clone(),
            busy: self.quick.busy,
            ..Default::default()
        }
    }
    pub fn stats(&self) -> Stats {
        let now = now_ns();
        if self.full_ever {
            self.live_stats(now, self.caught_up)
        } else {
            self.provisional_stats(now)
        }
    }

    /// Bound work by bytes, even in a multi-megabyte line. Only complete LF-terminated
    /// records enter the ledger. Never assemble a recognized image/tool response.
    pub fn advance(&mut self, budget: usize) -> io::Result<bool> {
        let meta = std::fs::metadata(&self.path)?;
        let len = meta.len();
        if len < self.read_pos
            || meta.created().ok() != self.created
            || (len == self.read_pos && self.modified != meta.modified().ok())
        {
            *self = Self::open(&self.path, &self.id)?;
        }
        self.modified = meta.modified().ok();
        let limit = len.min(self.read_pos.saturating_add(budget as u64));
        let mut buf = [0u8; READ_CHUNK];
        while self.read_pos < limit {
            let size = READ_CHUNK.min((limit - self.read_pos) as usize);
            let n = self.file.read(&mut buf[..size])?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.read_pos += n as u64;
            let mut data = &buf[..n];
            while !data.is_empty() {
                let end = memchr::memchr(b'\n', data);
                let chunk = &data[..end.unwrap_or(data.len())];
                let skip = self.ordinal > 0 && self.ordinal < self.history_start;
                self.dropping |= skip
                    || self.pending.len() + chunk.len() > LINE_LIMIT
                    || (self.pending.is_empty() && heavy(chunk));
                if !self.dropping {
                    if self.pending.is_empty() && end.is_some() {
                        consume_line(&mut self.state, chunk, self.ordinal, true);
                    } else {
                        self.pending.extend_from_slice(chunk);
                        if end.is_some() {
                            consume_line(&mut self.state, &self.pending, self.ordinal, true);
                        } else if heavy(&self.pending) {
                            self.dropping = true;
                            self.pending.clear();
                        }
                    }
                }
                let Some(i) = end else { break };
                self.pending.clear();
                if self.pending.capacity() > 256 * 1024 {
                    self.pending = Vec::new();
                }
                self.dropping = false;
                self.ordinal += 1;
                data = &data[i + 1..];
            }
        }
        let more = self.read_pos < len;
        self.caught_up = !more;
        self.full_ever |= !more;
        Ok(more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Tmp(PathBuf);

    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "dsh_data_test_{}_{}_{}.jsonl",
                std::process::id(),
                tag,
                n
            ));
            let _ = fs::remove_file(&path);
            Tmp(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn rec(ts: &str, kind: &str, payload: &str) -> String {
        format!("{{\"timestamp\":\"{ts}\",\"type\":\"{kind}\",\"payload\":{payload}}}\n")
    }

    fn meta(id: &str, extra: &str) -> String {
        format!(
            "{{\"timestamp\":\"2026-01-06T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"{extra}}}}}\n"
        )
    }

    fn append(path: &Path, text: &str) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn open_validates_meta_and_tail_quick_stats() {
        let tmp = Tmp::new("open");
        let call = r#"{"thread_id":"s","turn_id":"a","response_id":"r1","model":"gpt-test","usage":{"input_tokens":80,"cached_input_tokens":60,"output_tokens":20,"reasoning_output_tokens":4,"total_tokens":100},"thread_token_usage":{"input_tokens":80,"cached_input_tokens":60,"output_tokens":20,"reasoning_output_tokens":4,"total_tokens":100}}"#;
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"a","model_context_window":1000}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "turn_context",
            r#"{"turn_id":"a","model":"gpt-test","effort":"high"}"#,
        ));
        text.push_str(&rec("2026-01-06T10:00:02Z", "token_usage_record", call));
        text.push_str(&rec("2026-01-06T10:00:02Z", "token_usage_record", call));
        text.push_str(&rec(
            "2026-01-06T10:00:02Z",
            "event_msg",
            r#"{"type":"token_count","thread_id":"s","turn_id":"a","info":{"model_context_window":1000,"total_token_usage":{"total_tokens":999},"last_token_usage":{"input_tokens":900,"output_tokens":99,"total_tokens":999}}}"#,
        ));
        text.push_str(&rec("2026-01-06T10:00:02Z", "compacted", r#"{}"#));
        text.push_str(&rec(
            "2026-01-06T10:00:03Z",
            "event_msg",
            r#"{"type":"task_complete","turn_id":"a","duration_ms":2000,"time_to_first_token_ms":300}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:04Z",
            "event_msg",
            r#"{"type":"item_completed","turn_id":"a","item":{"type":"AgentMessage"},"content_token_count":74,"started_at_ms":1000,"completed_at_ms":3707}"#,
        ));
        fs::write(tmp.path(), &text).unwrap();

        assert!(Reader::open(tmp.path(), "other").is_err());
        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        let quick = reader.stats();
        assert_eq!(quick.total, Some(100));
        assert_eq!(quick.input, Some(80));
        assert_eq!(quick.cached, Some(60));
        assert_eq!(quick.output, Some(20));
        assert_eq!(quick.used, None);
        assert_eq!(quick.window, Some(1000));
        assert_eq!(quick.model, "gpt-test");
        assert!(!quick.complete);
        assert_eq!(quick.turns, None);
        assert_eq!(quick.steps, None);
        assert_eq!(quick.speed, None);

        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, Some(100));
        assert_eq!(s.input, Some(80));
        assert_eq!(s.cached, Some(60));
        assert_eq!(s.output, Some(20));
        assert_eq!(s.used, None);
        assert_eq!(s.last_parts, None);
        assert_eq!(s.window, Some(1000));
        assert_eq!(s.turns, Some(1));
        assert_eq!(s.steps, Some(1));
        assert_eq!(s.compacts, Some(1));
        assert_eq!(s.ttft_ms, Some(300));
        assert!(!s.busy);
        assert_eq!(s.model, "gpt-test");
        assert!(s.complete);
        let speed = s.speed.unwrap();
        assert!((speed - 74_000.0 / 2707.0).abs() < 1e-9);
    }

    #[test]
    fn duplicate_in_modern_format_cannot_revive_compacted_context() {
        let mut s = State::new("s", 0);
        let usage = serde_json::json!({"input_tokens":90,"cached_input_tokens":20,"output_tokens":10,"total_tokens":100});
        let legacy = serde_json::json!({
            "type":"event_msg","timestamp":"2026-01-06T10:00:01Z",
            "payload":{"type":"token_count","turn_id":"t",
                "info":{"total_token_usage":usage,"last_token_usage":usage}}
        });
        s.consume(&legacy, 1, false);
        assert_eq!(s.latest_used, Some(100));
        let compact = serde_json::json!({
            "type":"compacted","timestamp":"2026-01-06T10:00:02Z","payload":{}
        });
        s.consume(&compact, 2, false);
        let duplicate = serde_json::json!({
            "type":"token_usage_record","timestamp":"2026-01-06T10:00:03Z",
            "payload":{"turn_id":"t","response_id":"r","usage":usage,"thread_token_usage":usage}
        });
        s.consume(&duplicate, 3, false);
        assert_eq!(s.latest_used, None);
        assert_eq!(s.last_parts, None);
        assert_eq!(s.calls_count, 1);
        assert_eq!(s.total.total, 100);
    }

    #[test]
    fn compaction_waits_for_new_reading_even_when_old_notification_arrives_late() {
        let mut state = State::new("s", 0);
        let read = |stamp: &str, response: &str, size: u64| {
            let at = parse_time(stamp).unwrap();
            let usage = Usage::read(
                &serde_json::json!({"input_tokens":size,"cached_input_tokens":0,"output_tokens":0,"total_tokens":size}),
            );
            Call {
                at,
                turn: "t".into(),
                model: "m".into(),
                response: response.into(),
                usage,
            }
        };
        state.add_call(
            read("2026-01-06T10:00:01Z", "1", 900),
            Usage::default(),
            false,
        );
        state.consume(&serde_json::json!({"type":"compacted","timestamp":"2026-01-06T10:00:03Z","payload":{}}),1,false);
        state.add_call(
            read("2026-01-06T10:00:02Z", "2", 950),
            Usage::default(),
            false,
        );
        assert_eq!(state.latest_used, None);
        state.add_call(
            read("2026-01-06T10:00:04Z", "3", 75),
            Usage::default(),
            false,
        );
        assert_eq!(state.latest_used, Some(75));
        assert_eq!(state.last_parts, Some([75, 0, 0]));
        assert_eq!(state.total.total, 1925);
    }
    #[test]
    fn legacy_token_count_window_and_late_turn() {
        let tmp = Tmp::new("legacy");
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"a","model_context_window":1000}"#,
        ));
        let count_a = r#"{"type":"token_count","thread_id":"s","turn_id":"a","info":{"model_context_window":1000,"total_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":20,"total_tokens":120},"last_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":20,"total_tokens":120}}}"#;
        text.push_str(&rec("2026-01-06T10:00:02Z", "event_msg", count_a));
        text.push_str(&rec("2026-01-06T10:00:02Z", "event_msg", count_a));
        text.push_str(&rec(
            "2026-01-06T10:00:03Z",
            "event_msg",
            r#"{"type":"task_complete","turn_id":"a","duration_ms":2000,"time_to_first_token_ms":500}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:04Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"b"}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:04Z",
            "turn_context",
            r#"{"turn_id":"b","model":"model-b","effort":"high"}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:04.500Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"b","response_id":"rb","model":"model-b","usage":{"input_tokens":200,"cached_input_tokens":100,"output_tokens":30,"total_tokens":230},"thread_token_usage":{"input_tokens":300,"cached_input_tokens":160,"output_tokens":50,"total_tokens":350}}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:04.600Z",
            "event_msg",
            r#"{"type":"token_count","thread_id":"s","turn_id":"b","info":{"model_context_window":2000,"total_token_usage":{"total_tokens":9999},"last_token_usage":{"input_tokens":900,"output_tokens":99,"total_tokens":9999}}}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:05Z",
            "event_msg",
            r#"{"type":"task_complete","turn_id":"b","duration_ms":1000,"time_to_first_token_ms":100}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:06Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"a","response_id":"late-a","model":"old-model","usage":{"input_tokens":70,"cached_input_tokens":10,"output_tokens":5,"total_tokens":75},"thread_token_usage":{"input_tokens":370,"cached_input_tokens":170,"output_tokens":55,"total_tokens":425}}"#,
        ));
        fs::write(tmp.path(), &text).unwrap();

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, Some(425));
        assert_eq!(s.input, Some(370));
        assert_eq!(s.cached, Some(170));
        assert_eq!(s.output, Some(55));
        assert_eq!(s.used, Some(230));
        assert_eq!(s.window, Some(2000));
        assert_eq!(s.turns, Some(2));
        assert_eq!(s.steps, Some(3));
        assert_eq!(s.ttft_ms, Some(300));
        assert_eq!(s.speed, None); // A whole-turn average is not a measured reply speed.
        assert_eq!(s.model, "model-b");
        assert!(!s.busy);
        assert!(s.complete);
    }

    #[test]
    fn budget_partial_line_and_append() {
        let tmp = Tmp::new("budget");
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        for (i, total) in [10u64, 20, 30].iter().enumerate() {
            let ts = format!("2026-01-06T10:00:0{}Z", i + 1);
            let input = total * 6 / 10;
            let cached = total * 2 / 10;
            let output = total * 4 / 10;
            let payload = format!(
                r#"{{"thread_id":"s","turn_id":"t","response_id":"r{total}","model":"m","usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{output},"total_tokens":{total}}},"thread_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"output_tokens":{output},"total_tokens":{total}}}}}"#
            );
            text.push_str(&rec(&ts, "token_usage_record", &payload));
        }
        fs::write(tmp.path(), &text).unwrap();

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(reader.advance(1).unwrap());
        assert_eq!(reader.stats().steps, None);
        assert!(reader.advance(1).unwrap());
        assert!(reader.advance(1).unwrap());
        assert_eq!(reader.read_pos, 3);
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(3));
        assert_eq!(s.total, Some(30));
        assert_eq!(s.input, Some(18));
        assert_eq!(s.cached, Some(6));
        assert_eq!(s.output, Some(12));
        assert_eq!(s.used, Some(30));
        assert_eq!(s.model, "m");
        assert!(s.complete);

        let fourth = rec(
            "2026-01-06T10:00:04Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"t","response_id":"r40","model":"m","usage":{"input_tokens":24,"cached_input_tokens":8,"output_tokens":16,"total_tokens":40},"thread_token_usage":{"input_tokens":24,"cached_input_tokens":8,"output_tokens":16,"total_tokens":40}}"#,
        );
        let split = fourth.len() / 2;
        append(tmp.path(), &fourth[..split]);
        assert!(!reader.advance(usize::MAX).unwrap());
        assert_eq!(reader.stats().steps, Some(3));
        assert_eq!(reader.stats().total, Some(30));
        append(tmp.path(), &fourth[split..]);
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(4));
        assert_eq!(s.total, Some(40));
        assert_eq!(s.input, Some(24));
        assert_eq!(s.cached, Some(8));
        assert_eq!(s.output, Some(16));
        assert_eq!(s.used, Some(40));
        assert!(s.complete);
    }

    #[test]
    fn cross_chunk_unicode_and_split_partial() {
        let tmp = Tmp::new("unicode");
        let ts = "2026-01-06T10:05:00Z";
        let prefix = format!("{{\"timestamp\":\"{ts}\",\"type\":\"token_usage_record\",");
        let body = r#""payload":{"thread_id":"s","turn_id":"t","response_id":"u","model":"中文模型","usage":{"input_tokens":10,"cached_input_tokens":2,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":10,"cached_input_tokens":2,"output_tokens":5,"total_tokens":15}}}"#;
        let idx = body.find('中').unwrap();
        let pad = 65535usize.saturating_sub(meta("s", "").len() + prefix.len() + idx);
        let line1 = format!("{}{}{}\n", prefix, " ".repeat(pad), body);
        assert_eq!(
            &line1.as_bytes()[65535 - meta("s", "").len()..65538 - meta("s", "").len()],
            "中".as_bytes()
        );

        let line2 = rec(
            "2026-01-06T10:06:00Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"t","response_id":"u2","model":"中文模型2","usage":{"input_tokens":20,"cached_input_tokens":5,"output_tokens":10,"total_tokens":30},"thread_token_usage":{"input_tokens":30,"cached_input_tokens":7,"output_tokens":15,"total_tokens":45}}"#,
        );
        let cut = line2.find('中').unwrap() + 1;
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&line1);
        let mut text = text.into_bytes();
        text.extend_from_slice(&line2.as_bytes()[..cut]);
        fs::write(tmp.path(), &text).unwrap();

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        let quick = reader.stats();
        assert_eq!(quick.total, Some(15));
        assert_eq!(quick.used, Some(15));
        assert_eq!(quick.model, "中文模型");
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(1));
        assert_eq!(s.total, Some(15));
        assert_eq!(s.model, "中文模型");
        assert!(s.complete);

        OpenOptions::new()
            .append(true)
            .open(tmp.path())
            .unwrap()
            .write_all(&line2.as_bytes()[cut..])
            .unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(2));
        assert_eq!(s.total, Some(45));
        assert_eq!(s.input, Some(30));
        assert_eq!(s.cached, Some(7));
        assert_eq!(s.output, Some(15));
        assert_eq!(s.used, Some(30));
        assert_eq!(s.model, "中文模型2");
    }

    #[test]
    fn overlong_line_is_skipped() {
        let tmp = Tmp::new("huge");
        let mut file = File::create(tmp.path()).unwrap();
        file.write_all(meta("s", "").as_bytes()).unwrap();
        file.write_all(b"{\"type\":\"other\",\"payload\":\"")
            .unwrap();
        let chunk = vec![b'x'; 65536];
        for _ in 0..(LINE_LIMIT / 65536 + 2) {
            file.write_all(&chunk).unwrap();
        }
        file.write_all(b"\"}\n").unwrap();
        file.write_all(
            rec(
                "2026-01-06T10:00:01Z",
                "token_usage_record",
                r#"{"thread_id":"s","turn_id":"t","response_id":"r","model":"m","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}"#,
            )
            .as_bytes(),
        )
        .unwrap();
        drop(file);

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(1));
        assert_eq!(s.total, Some(15));
        assert_eq!(s.used, Some(15));
        assert_eq!(s.model, "m");
        assert!(s.complete);
    }

    #[test]
    fn truncation_resets_replay() {
        let tmp = Tmp::new("truncate");
        let mut old = String::new();
        old.push_str(&meta("s", ""));
        old.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"t","response_id":"r1","model":"m","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}"#,
        ));
        old.push_str(&rec(
            "2026-01-06T10:00:02Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"t","response_id":"r2","model":"m","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":20,"output_tokens":10,"total_tokens":30}}"#,
        ));
        old.push_str(&rec(
            "2026-01-06T10:00:03Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"t","response_id":"r3","model":"m","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":30,"output_tokens":15,"total_tokens":45}}"#,
        ));
        fs::write(tmp.path(), &old).unwrap();

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        assert_eq!(reader.stats().steps, Some(3));
        assert_eq!(reader.stats().total, Some(45));

        let mut fresh = String::new();
        fresh.push_str(&meta("s", ""));
        fresh.push_str(&rec(
            "2026-01-06T11:00:00Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"u","response_id":"n1","model":"new-model","usage":{"input_tokens":40,"cached_input_tokens":5,"output_tokens":15,"total_tokens":55},"thread_token_usage":{"input_tokens":40,"cached_input_tokens":5,"output_tokens":15,"total_tokens":55}}"#,
        ));
        assert!(fresh.len() < old.len());
        fs::write(tmp.path(), &fresh).unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(1));
        assert_eq!(s.total, Some(55));
        assert_eq!(s.input, Some(40));
        assert_eq!(s.cached, Some(5));
        assert_eq!(s.output, Some(15));
        assert_eq!(s.used, Some(55));
        assert_eq!(s.model, "new-model");
        assert!(s.complete);
    }

    #[test]
    fn skips_inherited_lines_and_other_threads() {
        let tmp = Tmp::new("inherit");
        let mut text = String::new();
        text.push_str(&meta("child", ",\"subagent_history_start_ordinal\":4"));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"turn_id":"x","response_id":"copy","usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150}}"#,
        ));
        text.push_str(&meta("parent", ",\"subagent_history_start_ordinal\":99"));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"turn_id":"x","response_id":"copy2","usage":{"input_tokens":100,"output_tokens":50,"total_tokens":150}}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:02Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"a"}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:02Z",
            "turn_context",
            r#"{"turn_id":"a","model":"child-model","effort":"low"}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:02Z",
            "token_usage_record",
            r#"{"thread_id":"child","turn_id":"a","response_id":"own","model":"child-model","usage":{"input_tokens":10,"cached_input_tokens":2,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":10,"cached_input_tokens":2,"output_tokens":5,"total_tokens":15}}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:03Z",
            "token_usage_record",
            r#"{"thread_id":"other","turn_id":"a","response_id":"other","model":"other-model","usage":{"input_tokens":900,"output_tokens":99,"total_tokens":999},"thread_token_usage":{"input_tokens":900,"output_tokens":99,"total_tokens":999}}"#,
        ));
        fs::write(tmp.path(), &text).unwrap();

        assert!(Reader::open(tmp.path(), "parent").is_err());
        let mut reader = Reader::open(tmp.path(), "child").unwrap();
        let quick = reader.stats();
        assert_eq!(quick.total, Some(15));
        assert_eq!(quick.used, Some(15));
        assert_eq!(quick.model, "child-model");
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.steps, Some(1));
        assert_eq!(s.total, Some(15));
        assert_eq!(s.input, Some(10));
        assert_eq!(s.cached, Some(2));
        assert_eq!(s.output, Some(5));
        assert_eq!(s.used, Some(15));
        assert_eq!(s.turns, Some(0));
        assert_eq!(s.model, "child-model");
        assert!(s.complete);
    }

    #[test]
    fn tail_escalates_for_earlier_model_and_window() {
        let tmp = Tmp::new("tail");
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"a","model_context_window":1234}"#,
        ));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "turn_context",
            r#"{"turn_id":"a","model":"early-model","effort":"high"}"#,
        ));
        let filler = rec(
            "2026-01-06T10:00:02Z",
            "response_item",
            &format!(
                r#"{{"type":"message","role":"assistant","content":"{}"}}"#,
                "y".repeat(1000)
            ),
        );
        for _ in 0..90 {
            text.push_str(&filler);
        }
        text.push_str(&rec(
            "2026-01-06T10:00:03Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"a","response_id":"r","usage":{"input_tokens":400,"cached_input_tokens":100,"output_tokens":100,"total_tokens":500},"thread_token_usage":{"input_tokens":400,"cached_input_tokens":100,"output_tokens":100,"total_tokens":500}}"#,
        ));
        assert!(text.len() > 64 * 1024);
        assert!(text.len() < 128 * 1024);
        fs::write(tmp.path(), &text).unwrap();

        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        let quick = reader.stats();
        assert_eq!(quick.total, Some(500));
        assert_eq!(quick.used, Some(500));
        assert_eq!(quick.window, Some(1234));
        assert_eq!(quick.model, "early-model");
        assert!(!quick.complete);

        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, Some(500));
        assert_eq!(s.input, Some(400));
        assert_eq!(s.cached, Some(100));
        assert_eq!(s.output, Some(100));
        assert_eq!(s.used, Some(500));
        assert_eq!(s.window, Some(1234));
        assert_eq!(s.model, "early-model");
        assert_eq!(s.turns, Some(0));
        assert_eq!(s.steps, Some(1));
        assert!(s.complete);
    }

    #[test]
    fn changed_format_does_not_disable_other_metrics() {
        let mut s = State::new("s", 0);
        consume_line(&mut s,br#"  {"timestamp":"2026-01-06T10:00:01Z","type":"token_usage_record","payload":{"usage":{"changed":1}}}"#,1,false);
        assert!(!s.modern);
        consume_line(&mut s,br#"  {"timestamp":"2026-01-06T10:00:02Z","type":"event_msg","payload":{"type":"token_count","turn_id":"one","info":{"total_token_usage":{"total_tokens":500},"last_token_usage":{"total_tokens":150},"model_context_window":600}}}"#,2,false);
        assert_eq!(
            (s.total.total, s.latest_used, s.window),
            (500, Some(150), Some(600))
        );
        consume_line(&mut s,br#"{"timestamp":"2026-01-06T10:00:03Z","type":"event_msg","payload":{"type":"task_started","turn_id":"two","model_context_window":900}}"#,3,false);
        assert_eq!(
            (s.total.total, s.latest_used, s.window),
            (500, None, Some(900))
        );
    }
    #[test]
    fn missing_fields_and_zero_usage() {
        let tmp = Tmp::new("missing");
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"a","response_id":"r1","usage":{"input_tokens":10}}"#,
        ));
        fs::write(tmp.path(), &text).unwrap();
        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, None);
        assert_eq!(s.input, Some(10));
        assert_eq!(s.cached, None);
        assert_eq!(s.output, None);
        assert_eq!(s.used, None);
        assert_eq!(s.model, "");
        assert_eq!(s.turns, Some(0));
        assert_eq!(s.steps, Some(1));
        assert!(s.complete);

        let zero = Tmp::new("zero");
        let mut text = String::new();
        text.push_str(&meta("z", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"thread_id":"z","turn_id":"a","response_id":"r1","usage":{"input_tokens":0,"cached_input_tokens":0,"output_tokens":0,"total_tokens":0}}"#,
        ));
        fs::write(zero.path(), &text).unwrap();
        let mut reader = Reader::open(zero.path(), "z").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, Some(0));
        assert_eq!(s.input, Some(0));
        assert_eq!(s.cached, Some(0));
        assert_eq!(s.output, Some(0));
        assert_eq!(s.used, Some(0));
        assert_eq!(s.steps, Some(1));
        assert!(s.complete);

        let derived = Tmp::new("derived");
        let mut text = String::new();
        text.push_str(&meta("d", ""));
        text.push_str(&rec(
            "2026-01-06T10:00:01Z",
            "token_usage_record",
            r#"{"thread_id":"d","turn_id":"a","response_id":"r1","usage":{"input_tokens":10,"cached_input_tokens":2,"output_tokens":5}}"#,
        ));
        fs::write(derived.path(), &text).unwrap();
        let mut reader = Reader::open(derived.path(), "d").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, Some(15));
        assert_eq!(s.input, Some(10));
        assert_eq!(s.cached, Some(2));
        assert_eq!(s.output, Some(5));
        assert_eq!(s.used, Some(15));
        assert!(s.complete);

        let empty = Tmp::new("empty");
        fs::write(empty.path(), meta("e", "")).unwrap();
        let mut reader = Reader::open(empty.path(), "e").unwrap();
        let s = reader.stats();
        assert_eq!(s.total, None);
        assert_eq!(s.used, None);
        assert_eq!(s.window, None);
        assert_eq!(s.model, "");
        assert_eq!(s.turns, None);
        assert_eq!(s.steps, None);
        assert!(!s.complete);
        assert!(!reader.advance(usize::MAX).unwrap());
        let s = reader.stats();
        assert_eq!(s.total, None);
        assert_eq!(s.turns, Some(0));
        assert_eq!(s.steps, Some(0));
        assert_eq!(s.compacts, Some(0));
        assert_eq!(s.speed, None);
        assert_eq!(s.ttft_ms, None);
        assert!(!s.busy);
        assert!(s.complete);
    }

    #[test]
    fn busy_tracks_active_turn() {
        let tmp = Tmp::new("busy");
        let mut text = String::new();
        text.push_str(&meta("s", ""));
        text.push_str(&rec(
            "2099-01-01T00:00:00Z",
            "event_msg",
            r#"{"type":"task_started","turn_id":"a"}"#,
        ));
        text.push_str(&rec(
            "2099-01-01T00:00:01Z",
            "token_usage_record",
            r#"{"thread_id":"s","turn_id":"a","response_id":"r","model":"m","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"thread_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}"#,
        ));
        fs::write(tmp.path(), &text).unwrap();
        let mut reader = Reader::open(tmp.path(), "s").unwrap();
        assert!(!reader.advance(usize::MAX).unwrap());
        assert!(reader.stats().busy);
        append(
            tmp.path(),
            &rec(
                "2099-01-01T00:00:02Z",
                "event_msg",
                r#"{"type":"task_complete","turn_id":"a","duration_ms":1000,"time_to_first_token_ms":100}"#,
            ),
        );
        assert!(!reader.advance(usize::MAX).unwrap());
        assert!(!reader.stats().busy);
    }

    #[test]
    fn partial_tail_never_claims_inherited_or_local_sum() {
        let tmp = Tmp::new("privacy");
        let call = rec(
            "2026-11-01T00:00:00Z",
            "token_usage_record",
            r#"{"thread_id":"s","response_id":"r","usage":{"total_tokens":10}}"#,
        );
        let filler = "x".repeat(300 * 1024) + "\n";
        for (attr, expected) in [
            ("", Some(10)),
            (",\"subagent_history_start_ordinal\":4", None),
        ] {
            fs::write(tmp.path(), meta("s", attr) + &filler + &call).unwrap();
            let mut r = Reader::open(tmp.path(), "s").unwrap();
            assert_eq!(r.stats().total, None);
            while r.advance(5000).unwrap() {}
            assert_eq!(r.stats().total, expected);
        }
    }
}
