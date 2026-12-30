//! Stage only the next rows of the actual filtered list. A rapid jump
//! replaces the prediction instead of queuing every row crossed by a fling.
use super::*;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Ahead {
    row: Option<usize>,
    backwards: bool,
    pub(super) indices: Vec<usize>,
}

impl Cache {
    pub(in crate::materials) fn follow_scroll(
        &mut self, visible: Range<usize>, cols: usize, list: &[usize],
    ) {
        let ahead = &mut self.ahead;
        ahead.indices.clear();
        if visible.is_empty() || cols == 0 || self.low || self.uploads.painting {
            return;
        }
        if let Some(first) = ahead.row.replace(visible.start) && first != visible.start {
            ahead.backwards = first > visible.start;
        }
        let rows = list.len().div_ceil(cols);
        if visible.start == 0 {
            ahead.backwards = false;
        } else if visible.end == rows {
            ahead.backwards = true;
        }
        for step in 1..=2 {
            let row = if ahead.backwards {
                visible.start.checked_sub(step)
            } else {
                visible.end.checked_add(step - 1).filter(|r| *r < rows)
            };
            let Some(start) = row.and_then(|r| r.checked_mul(cols)) else { break; };
            let Some(rest) = list.get(start..) else { break; };
            ahead.indices.extend(rest.iter().take(cols).take(24 - ahead.indices.len()).copied());
            if ahead.indices.len() >= 24 { break; }
        }
    }

    // Called after all on-screen widgets (including the inspector) have
    // requested their pixels. Transfer and worker limits are shared. A
    // missing visible thumbnail immediately reclaims speculative slots.
    pub(super) fn read_ahead(&mut self, ctx: &Context, cards: &[Card]) {
        if self.low || self.uploads.painting || !self.requests.is_empty() {
            return;
        }
        let nearby = std::mem::take(&mut self.ahead.indices);
        for &i in &nearby {
            if let Some(card) = cards.get(i) {
                let _ = self.show(ctx, card, 300);
            }
        }
        self.ahead.indices = nearby;
    }

    // A completed read-ahead ticket can be waiting for next frame's
    // texture upload when a new row becomes visible. Preserve only those
    // tickets that still predict the next rows, in spare worker slots.
    // New visible cards always reclaim their slots first.
    pub(super) fn retain_pending(&mut self, cards: &[Card], max_jobs: usize) {
        let mut spare = max_jobs.saturating_sub(self.requests.len());
        if spare > 0 && !self.waiting.is_empty() && !self.low && !self.uploads.painting {
            for &index in &self.ahead.indices {
                let Some(card) = cards.get(index) else { continue };
                let key = self.key(card, 300);
                if self.waiting.contains_key(&key) && !self.requests.contains(&key) {
                    self.requests.push(key);
                    spare -= 1;
                    if spare == 0 { break; }
                }
            }
        }
        self.waiting.retain(|key, _| self.requests.contains(key));
        self.uploads.staged.retain(|key, _| self.waiting.contains_key(key));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::decoded;
    use super::*;

    #[test]
    fn bounded_prefetch_follows_actual_sorted_rows_and_reverses_on_a_fling() {
        let mut cache = Cache::default();
        let list: Vec<_> = (0..100).rev().collect();
        cache.follow_scroll(0..2, 4, &list);
        assert_eq!(cache.ahead.indices, list[8..16]);
        cache.follow_scroll(20..24, 4, &list);
        assert_eq!(cache.ahead.indices, list[96..100]);
        cache.follow_scroll(19..23, 4, &list);
        assert_eq!(cache.ahead.indices, [27, 26, 25, 24, 31, 30, 29, 28]);
        cache.follow_scroll(1..4, 4, &list);
        assert_eq!(cache.ahead.indices, list[..4]);
        cache.follow_scroll(0..2, 4, &list);
        assert_eq!(cache.ahead.indices, list[8..16]);
        cache.follow_scroll(2..3, 20, &list);
        assert_eq!(cache.ahead.indices.len(), 24);
        cache.begin_frame(true, true, 2048, 1, false);
        cache.follow_scroll(0..2, 4, &list);
        assert!(cache.ahead.indices.is_empty());
    }

    #[test]
    fn next_row_displays_in_first_visible_frame_without_a_second_decode() {
        let ctx = Context::default();
        let mut cache = Cache::default();
        let pool = Scheduler::new(1, 4, 4096).unwrap();
        let cards = Library::samples(&Book::default());
        let list = [0, 1, 2, 3, 4, 5];
        cache.begin_frame(false, true, 4096, 1, false);
        cache.follow_scroll(0..1, 2, &list);
        assert!(cache.show(&ctx, &cards[0], 300).is_none());
        cache.read_ahead(&ctx, &cards);
        assert_eq!(cache.requests.len(), 1);
        cache.begin_frame(false, true, 4096, 2, false);
        cache.follow_scroll(0..1, 2, &list);
        cache.read_ahead(&ctx, &cards);
        let next = cache.key(&cards[2], 300);
        assert_eq!(cache.requests.first(), Some(&next));
        cache.waiting.insert(next, decoded(&pool, 45));
        cache.begin_frame(false, true, 4096, 3, false);
        cache.follow_scroll(0..1, 2, &list);
        cache.read_ahead(&ctx, &cards);
        assert_eq!(cache.uploads.remaining, 1);
        cache.begin_frame(false, true, 4096, 4, false);
        let shown = cache.show(&ctx, &cards[2], 300).unwrap();
        assert_eq!(shown.color(pos2(0., 0.)), Some([45, 24, 42]));
        assert_eq!(cache.uploads.remaining, 2);
        assert!(cache.requests.is_empty());
        cache.close_browser();
        cache.begin_frame(false, true, 4096, 5, false);
        assert!(cache.show(&ctx, &cards[2], 300).is_some());
    }
}
