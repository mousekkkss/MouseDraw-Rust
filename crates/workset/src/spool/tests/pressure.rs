//! Only the process running this test has its virtual memory limited.
use super::*;

fn gate(phase: &str) {
    println!("spool_gate {phase}");
    std::io::stdout().flush().unwrap();
    let mut input = String::new();
    std::io::stdin().read_line(&mut input).unwrap();
    assert_eq!(input.trim(), "go");
}

fn data() -> Tiles {
    let mut value = noise();
    for i in 0..4 {
        let mut colors = vec![[0;4]; PIXELS];
        for (x,p) in colors.iter_mut().enumerate() {
            let q = (x as u16).wrapping_mul(5317);
            *p = if i == 0 { [q, !q, q.rotate_left(2), 65535] }
                else { [i as u16, 431, 221, q.wrapping_mul(i as u16)] };
        }
        value.set([i,0], Some(Arc::new(Tile::from_pixels(colors).unwrap())));
    }
    value
}

fn check(actual: &Tiles) {
    let expected = data();
    assert_eq!(expected.len(), actual.len());
    for (k,t) in expected.iter() { assert!(actual.tile(k).unwrap().same_pixels(t)); }
}

#[test]
#[ignore="isolated transient pressure on a single archive operation"]
fn limited_archive() {
    let path = tempdir().unwrap();
    let spool = Spool::new(path.path(), 12 << 20).unwrap();
    let mode = std::env::var("MD_SPOOL_PROBE").unwrap();
    let ctx = Context::standalone();
    let prior = spool.store(&[solid(71)], &ctx).unwrap();
    let charge = spool.used_bytes();
    let result = if mode == "write" {
        let source = data();
        gate("start");
        let first = spool.store(std::slice::from_ref(&source), &ctx);
        gate("release");
        check(&source);
        let success = first.is_ok();
        if !success { assert_eq!(spool.used_bytes(), charge); }
        let final_value = first.unwrap_or_else(|_| spool.store(&[source], &ctx).unwrap());
        check(&final_value.restore(&ctx).unwrap()[0]);
        success
    } else {
        assert_eq!(mode, "read");
        let record = spool.store(&[data()], &ctx).unwrap();
        let bytes = spool.used_bytes();
        gate("start");
        let attempt = record.restore(&ctx);
        gate("release");
        assert_eq!(spool.used_bytes(), bytes);
        let success = attempt.is_ok();
        let restored = attempt.unwrap_or_else(|_| record.restore(&ctx).unwrap());
        check(&restored[0]);
        success
    };
    assert_eq!(prior.restore(&ctx).unwrap()[0].pixel(31,17)[0], 71);
    assert_eq!(spool.used_bytes(), charge);
    println!("spool_safe {mode} {result}");
}

#[test]
#[ignore="repeated history with absolute headroom fixed before warming the writer"]
fn limited_succession() {
    let path = tempdir().unwrap();
    let spool = Spool::new(path.path(), 12 << 20).unwrap();
    let mode = std::env::var("MD_SPOOL_PROBE").unwrap();
    let ctx = Context::standalone();
    const CAP: usize = 16 << 20;
    let mut original = Document::new(1024, 1024, Depth::Sixteen).unwrap();
    original.active_mut().pixels = data();
    let mut next = original.clone();
    if mode == "amend" {
        next.active_mut().pixels.row_mut(15, 9, 1024)[0] = [15, 65535, 11, 0];
    }
    gate("cold");
    let prior = spool.freeze_history(&original, None, CAP, &ctx).unwrap();
    let bytes = spool.used_bytes();
    gate("start");
    let ok = if mode == "switch" {
        let first = prior.thaw_with_limit(&ctx, CAP);
        gate("release");
        let ok = first.is_ok();
        let loaded = first.unwrap_or_else(|_| prior.thaw_with_limit(&ctx, CAP).unwrap());
        check(loaded.current_plane());
        ok
    } else {
        assert!(mode == "repeat" || mode == "amend");
        let save = || spool.freeze_history(&next, Some(&prior), CAP, &ctx);
        let first = save();
        gate("release");
        let ok = first.is_ok();
        if !ok { assert_eq!(bytes, spool.used_bytes()); }
        let archive = first.unwrap_or_else(|_| save().unwrap());
        let restored = archive.thaw_with_limit(&ctx, archive.restore_bytes()).unwrap();
        assert_eq!(next.current_plane().len(), restored.current_plane().len());
        for (xy, t) in next.current_plane().iter() {
            assert!(t.same_pixels(restored.current_plane().tile(xy).unwrap()));
        }
        ok
    };
    assert_eq!(bytes, spool.used_bytes());
    check(original.current_plane());
    drop(original);
    drop(next);
    check(prior.thaw_with_limit(&ctx, CAP).unwrap().current_plane());
    drop(prior);
    assert_eq!(spool.used_bytes(), 0);
    println!("spool_safe {mode} {ok}");
}
