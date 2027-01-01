use super::*;
use crate::scene::PAGE;
use std::collections::HashSet;

fn strip(n: u32) -> Document {
    let mut doc = Document::new(n * EDGE, EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, n * EDGE)[0] = [401, 77, 9, 65001];
    // Even identical sources at different coordinates need valid outputs.
    let tile = doc.current_plane().tile([0, 0]).unwrap().clone();
    for x in 1..n {
        doc.active_mut().pixels.set([x, 0], Some(tile.clone()));
    }
    doc
}

// Report (column, can use a narrow previous-frame update) for each job.
fn step(cache: &mut OutputCache, doc: &Document, level: u32, visible: Range<u32>, pages: u32)
    -> Vec<(u32, bool)>
{
    let h = (EDGE >> level) as f32;
    let w = doc.width as f32 / (1 << level) as f32;
    let corners = [Pos2::ZERO, pos2(w, 0.), pos2(w, h), pos2(0., h)];
    let mut scene = Scene::plan(doc, corners, Rect::EVERYTHING, 1., false).unwrap().unwrap();
    scene.tiles.retain(|s| visible.contains(&s.coord[0]));
    let capacity = (PAGE / (EDGE >> level)).pow(2) * pages;
    let update = cache.update(&scene, capacity);
    let mut occupied = HashSet::new();
    for (x, &address) in cache.grid.cells.iter().enumerate() {
        assert_eq!(address != 0, visible.contains(&(x as u32)));
        if address != 0 {
            assert!(address <= capacity && occupied.insert(address));
        }
    }
    let mut dirty: Vec<_> = update.dirty.iter().map(|j| {
        assert_eq!(cache.grid.cells[j.stack.coord[0] as usize], j.slot + 1);
        (j.stack.coord[0], !j.previous.is_empty())
    }).collect();
    dirty.sort_unstable();
    dirty
}

#[test]
fn paired_levels_invalidate_both_on_edits_and_slot_reassignment() {
    let mut doc = strip(129);
    let mut cache = OutputCache::default();
    assert_eq!(step(&mut cache, &doc, 3, 0..128, 1).len(), 128);
    assert!(cache.grid.cells[..128].iter().all(|&v| v <= 512));
    assert_eq!(step(&mut cache, &doc, 2, 0..128, 1).len(), 128);
    assert!(cache.grid.cells[..128].iter().all(|&v| v > 128));
    for level in [3, 2, 3, 2] {
        assert!(step(&mut cache, &doc, level, 0..128, 1).is_empty());
    }

    // The final bit must be usable. Only the level that has the old
    // pixels may operate on an edit rectangle. The other must rebuild.
    let x = 127 * EDGE;
    let w = doc.width;
    doc.active_mut().pixels.row_mut(x, 4, w)[0] = [71; 4];
    assert_eq!(step(&mut cache, &doc, 2, 0..128, 1), [(127, true)]);
    doc.active_mut().pixels.row_mut(x, 97, w)[0] = [4111; 4];
    assert_eq!(step(&mut cache, &doc, 3, 0..128, 1), [(127, false)]);
    assert_eq!(step(&mut cache, &doc, 2, 0..128, 1), [(127, false)]);
    assert!(step(&mut cache, &doc, 3, 0..128, 1).is_empty());

    // Column 128 takes the slot of the only non-visible column, 0.
    for level in [2, 3] {
        assert_eq!(step(&mut cache, &doc, level, 1..129, 1), [(128, false)]);
    }
    for level in [3, 2] {
        assert_eq!(step(&mut cache, &doc, level, 0..128, 1), [(0, false)]);
    }
}

#[test]
fn paired_levels_return_the_full_atlas_without_losing_valid_upper_slots() {
    let doc = strip(65);
    let mut cache = OutputCache::default();
    assert_eq!(step(&mut cache, &doc, 0, 0..8, 1).len(), 8);
    assert_eq!(step(&mut cache, &doc, 1, 2..7, 1).len(), 5);
    let held = cache.grid.cells[2..7].to_vec();
    assert!(held.iter().all(|&slot| slot > 32));
    // A larger viewport needs both halves plus one slot in array layer 1.
    let dirty = step(&mut cache, &doc, 1, 0..65, 2);
    assert_eq!(dirty.len(), 60);
    assert!(dirty.iter().all(|&(x, partial)| !partial && !(2..7).contains(&x)));
    assert_eq!(&cache.grid.cells[2..7], held.as_slice());
    assert!(cache.grid.cells.iter().any(|&slot| slot > 64));
    assert!(step(&mut cache, &doc, 1, 0..65, 2).is_empty());
    // A third level, a reduction in capacity and a document resize must
    // never reinterpret stale slots as valid pixels.
    assert_eq!(step(&mut cache, &doc, 1, 0..8, 1).len(), 8);
    assert_eq!(step(&mut cache, &doc, 0, 0..8, 1).len(), 8);
    assert_eq!(step(&mut cache, &doc, 2, 0..8, 1).len(), 8);
    assert_eq!(step(&mut cache, &strip(9), 2, 0..8, 1).len(), 8);
}
