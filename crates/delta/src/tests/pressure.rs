//! Generated collaboration payloads. No discovery, sockets or external assets.
use super::*;
use mousedraw_canvas::{Color, Tile, PIXELS};
use std::time::Instant;

const BUDGET: usize = 192<<20;

fn peak() -> usize {
    std::fs::read_to_string("/proc/self/status").unwrap().lines()
        .find_map(|s|s.strip_prefix("VmHWM:").map(|v|v.split_whitespace().next().unwrap().parse().unwrap())).unwrap()
}

fn fixture(kind: usize) -> (Document, Document, Vec<Arc<Tile>>, usize) {
    let mut a = Document::new(8192,8192,Depth::Sixteen).unwrap();
    for i in 2..=128 { a.layers.push(Layer::empty(i, "generated")); }
    for layer in &mut a.layers { layer.mask = Some(Tiles::default()); }
    let mut cold = Vec::new();
    let mut changed = 0;
    let mut next = Vec::new();
    let make = |v: Vec<Color>| {
        let page = Tile::from_pixels(v).unwrap();
        Arc::new(page.compact_for_memory().unwrap_or(page))
    };
    let n = [768,256,192,256][kind];
    for i in 0..n {
        let p = i%128;
        let key = [(i%64) as u32, (i/64) as u32];
        let mut state = 701821u32 + 17*i as u32;
        let mut pixel = || {
            state ^= state<<13;
            state ^= state>>17;
            state ^= state<<5;
            state as u16
        };
        let mut raw: Vec<Color> = (0..PIXELS).map(|at| {
            let v = [0;4].map(|_|pixel());
            match kind {
                0 if i%3==0 => v.map(|c| (c&255)*257),
                0 | 1 => [0,0,0,v[3]],
                2 => v,
                _ if ((at%128 + 128 - at/128 + i)%128)<5 => v,
                _ => [0;4],
            }
        }).collect();
        let original = make(raw.clone());
        if kind != 2 { cold.push(original.clone()); }
        let mask = i%2==1;
        let target = &mut a.layers[p];
        let tiles = if mask { target.mask.as_mut().unwrap() } else { &mut target.pixels };
        tiles.set(key,Some(original));
        if kind != 0 || i%64==0 || i%64==1 {
            raw[(i*73+11)%PIXELS] = [11,42331,i as u16,0];
            next.push((p,mask,key,make(raw)));
            changed+=1;
        }
    }
    let mut b = a.clone();
    for (p,mask,key,page) in next {
        let target = &mut b.layers[p];
        let tiles = if mask { target.mask.as_mut().unwrap() } else { &mut target.pixels };
        tiles.set(key,Some(page));
    }
    (a,b,cold,changed)
}

#[test]
#[ignore="cold live sender and synchronized receiver in a bounded process"]
fn collaborative_pages_cost() {
    let kind:usize=std::env::var("MD_DELTA_CASE").unwrap().parse().unwrap();
    let (before,after,pages,n) = fixture(kind);
    let retained = || pages.iter().map(|p|p.buffer_bytes()).sum::<usize>();
    let original = retained();
    let mut peaks=vec![peak()];
    let t=Instant::now();
    let patch = diff(&before,&after,BUDGET).unwrap();
    let diff_us = t.elapsed().as_micros();
    peaks.push(peak());
    assert_eq!(patch.changed_pages(),n);
    let t=Instant::now();
    let bytes=patch.encode(BUDGET).unwrap();
    let write_us=t.elapsed().as_micros();
    peaks.push(peak());
    let wire=cells::hash(&bytes);
    drop(patch);
    let t=Instant::now();
    let incoming=Delta::decode(&bytes,BUDGET).unwrap();
    let read_us=t.elapsed().as_micros();
    peaks.push(peak());
    let t=Instant::now();
    let copy=strict(&before,&incoming,BUDGET).unwrap();
    let apply_us=t.elapsed().as_micros();
    peaks.push(peak());
    let goal=digest(&after).unwrap();
    assert_eq!(goal,digest(&copy).unwrap());
    drop(copy);
    // The first changed pixel is (11,0). A disjoint edit on the very
    // same page must merge. Two competing edits must preserve the local one.
    let mut local = before.clone();
    local.layers[0].pixels.row_mut(7,0,8192)[0] = RED;
    let t=Instant::now();
    let merged=merge(&local,&incoming,BUDGET).unwrap();
    let merge_us=t.elapsed().as_micros();
    peaks.push(peak());
    assert_eq!(merged.layers[0].pixels.pixel(7,0),RED);
    assert_eq!(merged.layers[0].pixels.pixel(11,0),[11,42331,0,0]);
    local.layers[0].pixels.row_mut(11,0,8192)[0] = BLUE;
    assert!(merge(&local,&incoming,BUDGET).is_err());
    assert_eq!(local.layers[0].pixels.pixel(11,0),BLUE);
    let final_size=retained();
    let hex = |d:Digest| d.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let (wire,goal) = (hex(wire),hex(goal));
    let peaks = peaks.iter().map(usize::to_string).collect::<Vec<_>>().join(" ");
    println!("delta_case {kind} {n} {} {wire} {goal} {diff_us} {write_us} {read_us} {apply_us} {merge_us} {original} {final_size} {peaks}",bytes.len());
}
