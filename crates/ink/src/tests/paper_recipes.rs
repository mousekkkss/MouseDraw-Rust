use super::*;

#[test]
fn the_five_repeatable_fields_have_independent_ranges_and_no_image_source() {
    let cache = Cache::default();
    let noise = field();
    // First word of the specified xorshift stream, rounded once to f32.
    assert_eq!(noise[0], (0x3461_5283u32 as f64 / 4294967296.) as f32);
    let mut planes = Vec::new();
    for kind in [PaperKind::Paper,PaperKind::Rock,PaperKind::Fibre,PaperKind::Metal,PaperKind::Graphite] {
        let p = PaperRecipe { source: Some(kind), ..Default::default() };
        let sheet = cache.prepare(&p,None).unwrap();
        assert_eq!((sheet.width(),sheet.height()),(256,256));
        assert!(sheet.is_generated() && sheet.rgb().is_none());
        let words = sheet.coverage();
        match kind {
            PaperKind::Metal => assert!(words.iter().all(|&a|a>=49806)),
            PaperKind::Fibre => assert!(words.iter().all(|&a|a>=13107)),
            _ => {
                assert!(words.contains(&0));
                assert!(words.contains(&65535));
            }
        }
        assert!(planes.iter().all(|t:&Texture| t.coverage()!=words));
        let repeated = cache.prepare(&p,None).unwrap();
        assert_eq!(sheet.preview_key(),repeated.preview_key());
        assert!(cache.0.lock().unwrap().len() <= 2);
        planes.push(sheet);
    }
    let again = cache.prepare(&PaperRecipe {
        source: Some(PaperKind::Paper), ..Default::default()
    }, None).unwrap();
    assert_eq!(again.coverage(),planes[0].coverage());
}

#[test]
fn texture_tones_run_after_the_curve_and_before_its_material_barrier() {
    let source = Texture::new(1,1,vec![0]).unwrap();
    let cache = Cache::default();
    for (mode,dark,light) in [
        (PaperBlend::Multiply,16384,49151),
        (PaperBlend::Height,0,56360),
        (PaperBlend::Subtract,0,32768),
        (PaperBlend::Burn,0,40195),
        (PaperBlend::Contrast,28672,61439),
        (PaperBlend::Light,8192,57343),
    ] {
        let mut recipe = PaperRecipe {
            profile: Curve(vec![[0.,0.125],[1.,1.]]), brightness: 0.125,
            mode, ..Default::default()
        };
        let sample = |r:&PaperRecipe| cache.prepare(r, Some(&source)).unwrap().coverage()[0];
        assert_eq!(sample(&recipe), dark);
        recipe.invert = true;
        assert_eq!(sample(&recipe), light);
    }
    assert_eq!(source.coverage(),&[0]);
}

#[test]
fn the_cache_drops_images_reuses_rescaling_and_retains_all_native_bits() {
    let cache = Cache::default();
    let src = Texture::new(1,1,vec![17051]).unwrap();
    let owner = src.preview_owner();
    let recipe = PaperRecipe { stretch: 1.2,..Default::default() };
    let a = cache.prepare(&recipe,Some(&src)).unwrap();
    assert_eq!(a.coverage()[0],17051);
    let prior = cache.0.lock().unwrap()[0].base.clone();
    let adjusted = PaperRecipe { noise: 0.63, contrast: 0.3, ..recipe.clone() };
    let b = cache.prepare(&adjusted,Some(&src)).unwrap();
    assert_ne!(a.coverage(),b.coverage());
    assert!(Arc::ptr_eq(&prior, &cache.0.lock().unwrap()[0].base));
    drop(src);
    assert!(owner.upgrade().is_none());
    assert!(cache.prepare(&recipe,None).is_none());
    let next = Texture::new(1,1,vec![17052]).unwrap();
    let c = cache.prepare(&recipe,Some(&next)).unwrap();
    assert_eq!(c.coverage()[0],17052);
    assert!(!Arc::ptr_eq(&prior, &cache.0.lock().unwrap()[0].base));
}

#[test]
fn invalid_paper_values_are_normalized_once_and_empty_recipes_are_omitted() {
    let mut b = Brush::default();
    b.controls.paper_recipe = Some(PaperRecipe::default());
    let plain = b.normalized();
    assert!(plain.supports_ink6());
    assert!(serde_json::to_value(&plain).unwrap()["controls"].get("paper_recipe").is_none());
    let mut b = plain;
    b.controls.paper_recipe = Some(PaperRecipe {
        source: Some(PaperKind::Fibre), profile: Curve(vec![[0.,1.],[0.2,0.4],[0.2,0.1],[1.,0.]]),
        noise: 2., brightness: -2., contrast: f32::NAN, stretch: f32::INFINITY,
        ..Default::default()
    });
    let norm = b.normalized();
    assert_eq!(norm.clone().normalized(), norm);
    let settings = norm.controls.paper_recipe.unwrap();
    assert_eq!(settings.profile.0.len(),4);
    assert_eq!((settings.noise,settings.brightness,settings.contrast,settings.stretch),(1.,-1.,0.,1.));
}
