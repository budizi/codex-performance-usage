//! Lightweight streaming estimate. The rolling window retains counts and a
//! prefix fingerprint, never the assistant's text or a tokenizer dictionary.
use crate::quota::key;
use std::collections::VecDeque;
#[derive(Default)]
pub struct Window {
    points: VecDeque<(u64, f64)>,
    prefix: Option<(usize, u64)>,
}
fn units(s: &str) -> f64 {
    let mut total = 0.;
    for c in s.chars() {
        total += match c {
            '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' => 0.7,
            c if c.is_ascii_alphabetic() || c.is_ascii_whitespace() => 0.24,
            c if c.is_ascii_digit() => 0.34,
            c if c.is_ascii() => 0.55,
            _ => 0.8,
        }
    }
    total
}
impl Window {
    pub fn feed(&mut self, text: &str, t: u64) -> (Option<f64>, bool) {
        if text.is_empty() || text.len() > 48000 {
            *self = Self::default();
            return (None, false);
        }
        if self
            .prefix
            .is_some_and(|(n, h)| text.get(..n).is_none_or(|s| key(s) != h))
            || self
                .points
                .back()
                .is_some_and(|(ms, _)| t.saturating_sub(*ms) > 2500)
        {
            *self = Self::default()
        }
        let grew = self.prefix.is_some_and(|(n, _)| text.len() > n);
        if self.prefix.is_none() || grew {
            self.prefix = Some((text.len(), key(text)));
            self.points.push_back((t, units(text)));
        }
        while self.points.len() > 2 && t - self.points[0].0 > 2600 {
            self.points.pop_front();
        }
        let (first, a) = self.points[0];
        let (last, b) = *self.points.back().unwrap();
        if self.points.len() < 3 || last - first < 400 || b - a < 5. || t - last > 1200 {
            return (None, grew);
        }
        (
            Some(((b - a) * 1000. / (last - first) as f64).round()),
            true,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn six_hours_of_simulated_samples_stay_bounded() {
        let mut w = Window::default();
        let mut text = String::new();
        for i in 0..72000 {
            if i % 60 == 0 {
                text.clear();
            }
            text.push_str("模拟生成文本");
            let (rate, _) = w.feed(&text, i * 300);
            assert!(w.points.len() <= 10);
            assert_eq!(rate.is_some(), i % 60 >= 2);
        }
        assert_eq!(w.feed(&text, 21603000).0, None);
    }
    #[test]
    fn only_growing_assistant_text() {
        let mut w = Window::default();
        assert_eq!(w.feed("第一", 0).0, None);
        assert_eq!(w.feed("第一段连续增长", 500).0, None);
        let s = "第一段连续增长的文本用于测量";
        assert!(w.feed(s, 1000).0.is_some());
        assert_eq!(w.feed(s, 2300).0, None);
        assert_eq!(w.feed("下一条消息", 2350).0, None);
        assert_eq!(w.feed("下一条消息重新开始采样", 5500).0, None);
    }
}
