#[derive(Default, Debug, Clone, PartialEq)]
pub struct Stats {
    pub quota: crate::quota::Summary,
    pub live: Option<f64>,
    pub total: Option<u64>,
    pub input: Option<u64>,
    pub cached: Option<u64>,
    pub output: Option<u64>,
    pub last_parts: Option<[u64; 3]>,
    pub used: Option<u64>,
    pub window: Option<u64>,
    pub turns: Option<u64>,
    pub steps: Option<u64>,
    pub busy: bool,
    pub model: String,
    pub speed: Option<f64>,
    pub ttft_ms: Option<u64>,
    pub compacts: Option<u64>,
    pub complete: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Slot {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub dpi: u32,
}
