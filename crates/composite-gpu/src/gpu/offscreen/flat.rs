use super::*;

mod damage;

fn sheets(count: usize, depth: Depth, packed: bool) -> Document {
    let mut d=Document::new(WIDTH, HEIGHT, depth).unwrap();
    d.paper=None;
    let word=|v:u32| if depth==Depth::Sixteen {v as u16} else {(v%256) as u16*257};
    let tile=|value| {
        let t=mousedraw_canvas::Tile::from_pixels(vec![value;tiles::PIXELS]).unwrap();
        Arc::new(if packed {t.compact_rows().unwrap()} else {t})
    };
    for i in 0..count {
        if i>0 {d.layers.push(Layer::empty(i as u64+1,"Sheet"));}
        let l=&mut d.layers[i];
        let seed=i as u32+5;
        l.clip=i%4==1;
        l.opacity=word(seed*631+19637);
        l.fill_opacity=65117;
        if i%6==2 {l.blend=Blend::Multiply;}
        l.mask=Some(Tiles::default());
        l.mask_enabled=true;
        l.mask_density=(seed*433) as u16;
        for x in 0..2 {
            let s=seed+x;
            let c=[word(s*4301),word(s*281),word(s*1733),word(27161+81*s)];
            l.pixels.set([x,0],Some(tile(c)));
            l.mask.as_mut().unwrap().set([x,0],Some(tile([0,0,0,word(15859+137*s)])));
        }
    }
    d
}

fn same(a:&Capture,b:&Capture) {
    assert!(a.words==b.words, "16-bit atlas mismatch");
    assert!(a.screen==b.screen, "display mismatch");
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn masked_cover_preserves_every_word_on_edit_reveal_and_replacement() {
    use crate::scene::keep_masked_backdrop;
    use mousedraw_canvas::{Tile, effect::OLD_ROW};
    let mut gpu = pollster::block_on(Gpu::new());
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(WIDTH, HEIGHT, depth).unwrap();
        doc.paper = None;
        let page = |p: Color| {
            let pixel = if depth == Depth::Eight { p.map(|v| (v >> 8) * 257) } else { p };
            Arc::new(Tile::from_pixels(vec![pixel; tiles::PIXELS]).unwrap())
        };
        let mut cover = Layer::empty(2, "cover");
        cover.mask_enabled = true;
        cover.mask_density = 65535;
        cover.mask_default = 65535;
        let mut mask = Tiles::default();
        mask.set([0, 0], Some(page([19, 27, 51, 65535])));
        cover.mask = Some(mask);
        for x in 0..2 {
            let key = [x, 0];
            doc.active_mut().pixels.set(key, Some(page([13199, 41111, 57003, 65535])));
            cover.pixels.set(key, Some(page([51091, 711, 38731, 65535])));
        }
        doc.layers.push(cover);
        let mut clip = Layer::empty(3, "clipped adjustment");
        clip.metadata.insert(OLD_ROW.into(), r#"{"adjustment":{"id":"invert","values":[]}}"#.into());
        clip.clip = true;
        doc.layers.push(clip);
        trim(&mut gpu.renderer);
        let old = keep_masked_backdrop(|| gpu.draw(&doc, VIEW, Rect::EVERYTHING));
        trim(&mut gpu.renderer);
        let covered = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        same(&old, &covered);
        assert_eq!(old.stats.upload_bytes - covered.stats.upload_bytes, 2 * tiles::BYTES as u64);
        doc.active_mut().pixels.row_mut(51, 41, WIDTH)[0] = [65535, 0, 257, 65535];
        let hidden = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        assert_eq!(hidden.stats.composited_tiles, 0);
        same(&covered, &hidden);
        let closed = doc.clone();
        doc.layers[1].mask.as_mut().unwrap().row_mut(51, 41, WIDTH)[0][3] = 0;
        let visible = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        assert_eq!(visible.stats.composited_tiles, 1);
        assert_ne!(covered.words[41 * tiles::SIDE + 51], visible.words[41 * tiles::SIDE + 51]);
        let restored = gpu.draw(&closed, VIEW, Rect::EVERYTHING);
        same(&restored, &covered);
        trim(&mut gpu.renderer);
        same(&visible, &keep_masked_backdrop(|| gpu.draw(&doc, VIEW, Rect::EVERYTHING)));
        eprintln!("masked_upload depth={depth:?} before={} after={}",
                  old.stats.upload_bytes, covered.stats.upload_bytes);
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn packed_backgrounds_and_mask_edits_match_ordinary_uploads() {
    let mut gpu=pollster::block_on(Gpu::new());
    for n in [24,48,128] {
        for depth in [Depth::Eight, Depth::Sixteen] {
            trim(&mut gpu.renderer);
            let raw=sheets(n,depth,false);
            let first=gpu.draw(&raw,VIEW,Rect::EVERYTHING);
            let change=|d:&mut Document| {
                let l=&mut d.layers[n-2];
                l.pixels.row_mut(5,64,WIDTH)[0]=[49601,771,771,65535];
                l.mask.as_mut().unwrap().row_mut(5,64,WIDTH)[0][3]=65535;
            };
            let mut edit=raw.clone();
            change(&mut edit);
            let revised=gpu.draw(&edit,VIEW,Rect::EVERYTHING);
            drop(edit);
            trim(&mut gpu.renderer);
            let doc=sheets(n,depth,true);
            let flat=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
            same(&flat,&first);
            assert_eq!(flat.stats.upload_bytes,4*tiles::BYTES as u64);
            assert!(flat.stats.atlas_bytes<first.stats.atlas_bytes);
            assert_eq!(flat.stats.batches,1);
            let warm=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
            assert_eq!(warm.stats.batches,0);
            assert_eq!(warm.stats.upload_bytes,0);
            let mut next=doc.clone();
            change(&mut next);
            let written=gpu.draw(&next,VIEW,Rect::EVERYTHING);
            same(&written,&revised);
            assert_eq!(written.stats.reused_tiles,1);
            let restored=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
            same(&restored,&flat);
            assert_eq!(restored.stats.upload_bytes,0);
            // Changing the edit target does not change the composited result.
            let mut selected=doc.clone();
            selected.active=selected.layers[n-2].id;
            let same_view=gpu.draw(&selected,VIEW,Rect::EVERYTHING);
            same(&same_view,&flat);
            assert_eq!(same_view.stats.composited_tiles,0);
            trim(&mut gpu.renderer);
            let low=gpu.draw_budgeted(&selected,VIEW,Rect::EVERYTHING,8<<20,None);
            same(&low,&flat);
            assert!(low.stats.resident_bytes<=8<<20);
            change(&mut selected);
            let low_edit=gpu.draw_budgeted(&selected,VIEW,Rect::EVERYTHING,8<<20,None);
            same(&low_edit,&revised);
            assert_eq!(low_edit.stats.upload_bytes,16);
            eprintln!("gpu_sheets layers={n} depth={depth:?} raw={} raw_atlas={} upload={} atlas={} batches={} edit={} restore={}",
                      first.stats.upload_bytes,first.stats.atlas_bytes,flat.stats.upload_bytes,flat.stats.atlas_bytes,
                      flat.stats.batches,written.stats.upload_bytes,restored.stats.upload_bytes);
        }
    }
}
