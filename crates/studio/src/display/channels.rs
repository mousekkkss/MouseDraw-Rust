//! Full 16-bit transfer tables for the viewport. Generation runs on the
//! document scheduler. The main thread only polls tickets and clones Arcs.
use mousedraw_canvas::{Layer, Tile, effect, tiles};
use mousedraw_composite_gpu::{ChannelPages, ChannelSource};
use mousedraw_tone::Program;
use mousedraw_workset::{Context, Priority, Scheduler, Ticket};
use std::sync::{Arc, Weak};

const MAX_TABLES: usize = 8;
const RESERVATION: usize = 1 << 20;

fn build(p: &Program, ctx: &Context) -> Result<Arc<ChannelPages>, String> {
    let mut pages = Vec::with_capacity(4);
    for page in 0..4 {
        let mut words = Vec::with_capacity(tiles::PIXELS);
        for i in 0..tiles::PIXELS {
            if i % 256 == 0 { ctx.checkpoint()?; }
            let n = (page * tiles::PIXELS + i) as u16;
            // Do not evaluate a transparent gray. Most transfer functions
            // intentionally preserve the hidden RGB of transparent samples.
            let alpha = if p.settings.alpha_curve.is_empty() { 65535 } else { n.max(1) };
            words.push(p.apply([n, n, n, alpha], 0, 0));
        }
        let tile = Tile::from_pixels(words).ok_or("缺少通道表数据")?;
        pages.push(Arc::new(tile));
    }
    Ok(Arc::new(pages.try_into().map_err(|_| "通道表长度错误")?))
}

enum State {
    Loading(Ticket<Arc<ChannelPages>>),
    Ready(Arc<ChannelPages>),
    Unavailable,
}

struct Entry {
    recipe: Weak<Program>,
    state: State,
    last: u64,
}

/// Eight fully populated tables occupy four MiB. In-flight tables are also
/// charged against the shared scheduler's budget. Never evict a table needed
/// by the same frame, even for a file with more than eight adjustments.
#[derive(Default)]
pub(super) struct Tables {
    entries: Vec<Entry>,
    queue: Option<Scheduler>,
    frame: u64,
    pub(super) waiting: bool,
}

impl Tables {
    pub(super) fn setup(&mut self, queue: Option<Scheduler>) {
        self.queue = queue;
        self.waiting = false;
        self.frame = self.frame.wrapping_add(1);
        self.entries.retain(|entry| {
            self.queue.is_some() && entry.recipe.strong_count() != 0
                && (!matches!(entry.state, State::Loading(_)) || self.frame.wrapping_sub(entry.last) <= 2)
        });
    }
}

impl ChannelSource for Tables {
    fn rgba_pages(&mut self, layer: &Layer) -> Option<Arc<ChannelPages>> {
        if effect::compiled(layer)?.settings.alpha_curve.is_empty() { return None; }
        self.pages(layer)
    }
    fn pages(&mut self, layer: &Layer) -> Option<Arc<ChannelPages>> {
        let pool = self.queue.as_ref()?;
        let program = effect::compiled(layer)?;
        if !matches!(program.settings.command, 78 | 79 | 84 | 85 | 90)
        {
            return None;
        }
        if let Some(hit) = self.entries.iter_mut()
            .find(|e| std::ptr::eq(e.recipe.as_ptr(), Arc::as_ptr(&program)))
        {
            hit.last = self.frame;
            if let State::Loading(job) = &mut hit.state {
                let Some(result) = job.try_take() else {
                    self.waiting = true;
                    return None;
                };
                hit.state = result.map_or(State::Unavailable, State::Ready);
            }
            return match &hit.state {
                State::Ready(pages) => Some(pages.clone()),
                _ => None,
            };
        }
        if self.entries.len() >= MAX_TABLES {
            let i = self.entries.iter().enumerate()
                .filter(|(_, e)| e.last != self.frame)
                .min_by_key(|(_, e)| e.last)?.0;
            self.entries.swap_remove(i);
        }
        let recipe = Arc::downgrade(&program);
        let state = match pool.submit(Priority::Background, RESERVATION, move |ctx| build(&program, ctx)) {
            Ok(ticket) => {
                self.waiting = true;
                State::Loading(ticket)
            }
            Err(reason) if Scheduler::queue_full(&reason) => {
                self.waiting = true;
                return None;
            }
            Err(_) => State::Unavailable,
        };
        self.entries.push(Entry { recipe, state, last: self.frame });
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_tone::Adjustment;

    fn row(command: u16) -> Layer {
        let mut layer = Layer::empty(1, "通道调整");
        let mut a = Adjustment::new(command, [0; 3], [255; 3]).unwrap();
        match command {
            78 => { a.values[0] = 16.; a.values[6] = 1.23; a.values[14] = 207.; }
            79 => { a.curves[2][0].output = 14321; }
            84 => { a.values[0] = 12.; a.values[1] = -21.; }
            85 => { a.values[0] = -1.1; a.values[2] = 1.25; }
            _ => {}
        }
        effect::set_adjustment(&mut layer, &a).unwrap();
        layer
    }

    fn load(t: &mut Tables, l: &Layer) -> Arc<ChannelPages> {
        let start = std::time::Instant::now();
        loop {
            if let Some(pages) = t.pages(l) { return pages; }
            assert!(t.waiting && start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn every_code_in_every_channel_survives_background_construction_and_undo() {
        let mut tables = Tables::default();
        let pool = Scheduler::new(1, 4, 2 << 20).unwrap();
        for command in [78, 79, 84, 85, 90] {
            let l = row(command);
            tables.setup(Some(pool.clone()));
            assert!(tables.pages(&l).is_none() && tables.waiting);
            let pages = load(&mut tables, &l);
            let p = effect::compiled(&l).unwrap();
            for n in 0..=u16::MAX {
                let code = [n, !n, n.rotate_left(9), 30131];
                let expected = p.apply(code, 0, 0);
                for k in 0..3 {
                    let u = usize::from(code[k]);
                    assert_eq!(pages[u / tiles::PIXELS].pixels()[u % tiles::PIXELS][k], expected[k]);
                }
            }
            tables.setup(Some(pool.clone()));
            assert!(Arc::ptr_eq(&tables.pages(&l).unwrap(), &pages));
            let other = row(84);
            assert!(tables.pages(&other).is_none());
            assert!(Arc::ptr_eq(&tables.pages(&l).unwrap(), &pages));
        }
        tables.setup(None);
        assert!(tables.entries.is_empty());
    }

    #[test]
    fn alpha_table_maps_every_nontransparent_word_without_sacrificing_black_rgb() {
        let mut l = row(79);
        let mut a = (*effect::compiled(&l).unwrap().settings).clone();
        a.alpha_curve = a.curves[0].clone();
        a.alpha_curve[1].output = 42035;
        effect::set_adjustment(&mut l, &a).unwrap();
        let mut tables = Tables::default();
        tables.setup(Some(Scheduler::new(1, 4, 2 << 20).unwrap()));
        let pages = load(&mut tables, &l);
        assert!(tables.rgba_pages(&l).is_some());
        let p = effect::compiled(&l).unwrap();
        for n in 0..=u16::MAX {
            let expected = p.apply([n, n, n, n.max(1)], 0, 0);
            let u = usize::from(n);
            assert_eq!(pages[u / tiles::PIXELS].pixels()[u % tiles::PIXELS], expected);
        }
    }

    #[test]
    fn old_work_cannot_install_after_edit_or_replace_a_curve_needed_by_this_frame() {
        let pool = Scheduler::new(1, 8, 2 << 20).unwrap();
        let mut t = Tables::default();
        t.setup(Some(pool.clone()));
        let layers: Vec<_> = (0..=MAX_TABLES).map(|_| row(85)).collect();
        let first = load(&mut t, &layers[0]);
        for layer in &layers[1..MAX_TABLES] { load(&mut t, layer); }
        assert!(t.pages(&layers[MAX_TABLES]).is_none());
        assert!(Arc::ptr_eq(&first, &t.pages(&layers[0]).unwrap()));
        assert_eq!(t.entries.len(), MAX_TABLES);
        t.setup(Some(pool));
        let next = load(&mut t, &layers[MAX_TABLES]);
        assert!(!Arc::ptr_eq(&next, &first));
        assert_eq!(t.entries.len(), MAX_TABLES);
    }
}
