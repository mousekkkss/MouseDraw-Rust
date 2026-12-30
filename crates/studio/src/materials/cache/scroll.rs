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
        cache.visible_grid(9);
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
