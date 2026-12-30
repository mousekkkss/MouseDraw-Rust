//! Deterministic queue accounting with real synthetic PNGs. A barrier marks
//! one worker turn; a slow CI host changes neither scroll timing nor totals.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Default)]
struct Totals {
    requests: usize,
    decodes: usize,
    blank_card_frames: usize,
}

fn sweep(cards: &[Card], lib: &Library, preserve: bool) -> Totals {
    let mut totals = Totals::default();
    let completed = Arc::new(AtomicUsize::new(0));
    let ctx = Context::default();
    let mut cache = Cache::default();
    let pool = Scheduler::new(1,8,128*MIB).unwrap();
    let list: Vec<_> = (0..cards.len()).collect();
    let seq = [0,0,0,1,1,2,2,3,3,2,1,0,0];
    const SLOTS: usize = 4;
    for (frame, row) in seq.into_iter().enumerate() {
        cache.begin_frame(false,false,4096,frame as u64,false);
        cache.visible_grid(3);
        for card in &cards[row*3..row*3+3] {
            if cache.show(&ctx,card,300).is_none() {
                totals.blank_card_frames += 1;
            }
        }
        cache.follow_scroll(row..row+1,3,&list);
        cache.read_ahead(&ctx,cards);
        totals.requests += cache.requests.iter().filter(|q| !cache.waiting.contains_key(*q)).count();
        if preserve {
            cache.retain_pending(cards,SLOTS);
        } else {
            // Baseline: discard all prefetch tickets on any visible miss.
            cache.waiting.retain(|k,_| cache.requests.contains(k));
        }
        for key in cache.requests.drain(..) {
            if cache.waiting.len()>=SLOTS { break; }
            if cache.waiting.contains_key(&key) { continue; }
            let item = cards.iter().find(|v|v.id()==key.0.as_str()).unwrap().clone();
            let library = lib.clone();
            let done = completed.clone();
            let side=key.1;
            let task = pool.submit(Priority::Interactive,12*MIB,move |ctx| {
                let result = library.preview(&item,side,12*MIB,ctx)?;
                let size = [result.width as usize,result.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size,&result.pixels);
                done.fetch_add(1,Ordering::Relaxed);
                Ok(Decoded { image:Arc::new(image),palette:result.palette,light_ink:false })
            }).unwrap();
            cache.waiting.insert(key,task);
        }
        pool.submit(Priority::Interactive,1,|_|Ok(())).unwrap().join().unwrap();
    }
    totals.decodes = completed.load(Ordering::Relaxed);
    assert_eq!(cache.ready.len(),cards.len());
    // A denser layout still has room for these narrow thumbnails. A new
    // density must not decode the same source just to give it a new key.
    cache.begin_frame(false,false,4096,30,false);
    cache.visible_grid(96);
    assert!(cache.key(&cards[0],300).1 < 300);
    for card in cards {
        assert!(cache.show(&ctx,card,300).is_some());
    }
    assert!(cache.requests.is_empty());
    assert_eq!(cache.uploads.remaining,2);
    totals
}

#[test]
fn scrolling_reuses_in_flight_neighbours_without_delaying_newly_visible_cards() {
    let dir=tempfile::tempdir().unwrap();
    let lib=Library::new(dir.path());
    let cards: Vec<Card>=(0..12).map(|i| {
        let plane = Texture::new(76,38,vec![((i+1)*4093) as u16;76*38]).unwrap();
        let source = materials::texture_image(&plane);
        let material = Material::from_image(&format!("合成图案 {i}"),Kind::Texture,source).unwrap();
        lib.store(material).unwrap()
    }).collect();
    let baseline=sweep(&cards,&lib,false);
    let current=sweep(&cards,&lib,true);
    eprintln!("material scroll: {baseline:?} -> {current:?}");
    assert_eq!(current.decodes,cards.len());
    assert!(current.requests < baseline.requests);
    assert!(current.decodes < baseline.decodes);
    assert!(current.blank_card_frames < baseline.blank_card_frames);
}

#[test]
fn oversized_or_inspector_only_images_cannot_pin_a_dense_low_memory_grid() {
    let ctx=Context::default();
    let mut cache=Cache::default();
    let cards=Library::samples(&Book::default());
    let card=&cards[0];
    cache.begin_frame(true,true,4096,1,false);
    cache.visible_grid(72);
    cache.fixture(&ctx,card,materials::Preview{
        width:300,height:300,pixels:vec![40;300*300*4],palette:vec![],
    });
    // Show the previous frame during the downgrade, but ask for the
    // budgeted size. A full-size inspector view cannot bridge a grid miss.
    assert!(cache.show(&ctx,card,300).is_some());
    assert_eq!(cache.requests,[cache.key(card,300)]);
    cache.ready.remove(&Key(card.id().to_owned(),300));
    assert!(cache.show(&ctx,card,300).is_none());
    assert_eq!(cache.requests.len(),1);
}

#[derive(Debug,Default)]
struct GridTotals {
    counts: Totals,
    blank_frames: usize,
    max_batch: usize,
    peak_bytes: usize,
    peak_slots: usize,
}

// One screen at 850 × 776 logical pixels, using the same card width,
// margins, row pitch and worker admission as the live browser.
fn first_screen(cards: &[Card], lib:&Library, android:bool, batch:bool) -> GridTotals {
    let ctx=Context::default();
    let mut desk=Desk::new(PathBuf::new(),android,None);
    let pool=Scheduler::new(1,16,256*MIB).unwrap();
    desk.resources.pool=Ok(pool.clone());
    desk.materials.cards=cards.to_vec();
    desk.materials.library=lib.clone();
    desk.materials.open=true;
    desk.materials.prefs.mode=Mode::Grid;
    desk.materials.reindex();
    let (cols,_,height)=desk.materials.grid_size(850.);
    let visible=(776./(height+12.)).ceil() as usize * cols;
    assert_eq!(visible,24);
    let mut sums=GridTotals::default();
    for frame in 0..24 {
        let cache=&mut desk.materials.cache;
        cache.begin_frame(false,android,4096,frame,false);
        cache.visible_grid(visible);
        if !batch { cache.uploads.grid_limit=2; }
        let mut blank=0;
        for card in &cards[..visible] {
            if cache.show(&ctx,card,300).is_none() { blank+=1; }
        }
        sums.max_batch=sums.max_batch.max(cache.uploads.grid_count as usize);
        let bytes=2*GRID_SLOT-cache.uploads.grid_bytes;
        sums.peak_bytes=sums.peak_bytes.max(bytes);
        assert_eq!(bytes,cache.uploads.grid_count as usize*300*108*4);
        if blank==0 { break; }
        sums.blank_frames+=1;
        sums.counts.blank_card_frames+=blank;
        sums.counts.requests+=cache.requests.iter().filter(|k|!cache.waiting.contains_key(*k)).count();
        let waiting=cache.waiting.len();
        desk.schedule_material_previews(&ctx);
        let cache=&desk.materials.cache;
        assert!(cache.failed.is_empty());
        sums.counts.decodes+=cache.waiting.len()-waiting;
        sums.peak_slots=sums.peak_slots.max(cache.waiting.len());
        assert!(cache.uploads.staged.len()<=cache.waiting.len());
        pool.submit(Priority::Background,1,|_|Ok(())).unwrap().join().unwrap();
    }
    let cache=&desk.materials.cache;
    assert_eq!(cache.ready.len(),visible);
    assert!(cache.uploads.staged.is_empty() && cache.waiting.is_empty());
    sums
}

#[test]
fn twenty_four_wide_thumbnails_use_spare_bytes_instead_of_extra_blank_frames() {
    let dir=tempfile::tempdir().unwrap();
    let lib=Library::new(dir.path());
    let cards: Vec<Card>=(0..24).map(|index| {
        let plane=Texture::new(300,108,vec![(2501*(index+1)) as u16;300*108]).unwrap();
        let source=materials::texture_image(&plane);
        let item=Material::from_image(&format!("合成笔迹 {index}"),Kind::Image,source).unwrap();
        lib.store(item).unwrap()
    }).collect();
    for android in [false,true] {
        let previous=first_screen(&cards,&lib,android,false);
        let next=first_screen(&cards,&lib,android,true);
        eprintln!("dense material grid android={android} {previous:?} -> {next:?}");
        assert_eq!(previous.counts.decodes,24);
        assert_eq!(next.counts.decodes,24);
        assert!(next.counts.requests<previous.counts.requests);
        assert!(next.counts.blank_card_frames<previous.counts.blank_card_frames);
        assert_eq!(previous.blank_frames,12);
        assert_eq!(next.blank_frames,5);
        assert_eq!(next.max_batch,5);
        assert!(next.peak_bytes<=720_000);
        assert!(next.peak_slots<=if android {6} else {8});
    }
}

#[test]
fn a_fling_drops_staged_pixels_when_their_source_leaves_view() {
    let ctx=Context::default();
    let mut cache=Cache::default();
    let pool=Scheduler::new(1,16,128*MIB).unwrap();
    let cards:Vec<Card>=(0..40).map(|i| Card::new(
        Meta::brush(format!("brush-{i}"),"同名".into()),Origin::Brush,0,&Book::default()
    )).collect();
    for frame in 0..5 {
        let start=frame*8;
        cache.begin_frame(false,false,4096,frame as u64,false);
        cache.visible_grid(24);
        for card in &cards[start..start+8] { assert!(cache.show(&ctx,card,300).is_none()); }
        cache.retain_pending(&cards,8);
        assert!(cache.uploads.staged.is_empty() && cache.waiting.is_empty());
        for key in cache.requests.drain(..) {
            let ticket=pool.submit(Priority::Interactive,MIB,move |_| {
                let image=egui::ColorImage::from_rgba_unmultiplied([300,108],&vec![241;300*108*4]);
                Ok(Decoded {image:Arc::new(image),palette:vec![],light_ink:false})
            }).unwrap();
            cache.waiting.insert(key,ticket);
        }
        pool.submit(Priority::Interactive,1,|_|Ok(())).unwrap().join().unwrap();
        // A pen contact must not consume a ticket or upload a texture.
        cache.begin_frame(false,false,4096,frame as u64,true);
        cache.visible_grid(24);
        for card in &cards[start..start+8] { assert!(cache.show(&ctx,card,300).is_none()); }
        assert_eq!(cache.uploads.grid_count,0);
        cache.begin_frame(false,false,4096,frame as u64,false);
        cache.visible_grid(24);
        for _ in 0..2 {
            for card in &cards[start..start+8] { let _=cache.show(&ctx,card,300); }
            assert_eq!(cache.uploads.grid_count,5);
            assert_eq!(cache.waiting.len(),3);
            assert_eq!(cache.uploads.staged.len(),3);
            cache.begin_frame(false,false,4096,frame as u64,false);
            cache.visible_grid(24);
        }
    }
    cache.close_browser();
    assert!(cache.uploads.staged.is_empty() && cache.waiting.is_empty());
}
