//! Isolated synthetic process. The parent changes only its child's soft
//! address-space limit, after the scheduler and the test runner are ready.
use super::*;

fn barrier(kind: &str) {
    println!("memory_barrier {kind} {}", std::process::id());
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "resume");
}

fn transient_spool(path: &Path, ctx: &Context, mode: &str) -> Result<()> {
    let dir = tempdir().unwrap();
    let spool = mousedraw_workset::Spool::new(dir.path(), 512 << 20)?;
    let (d, stamp) = load_for_editing(path, 256 << 20, ctx)?;
    let snap = spool.freeze_history(&d, None, 256 << 20, ctx)?;
    let before = spool.used_bytes();
    drop((d, stamp));
    barrier("start");
    let status = match snap.thaw_with_limit(ctx, 256 << 20) {
        Err(e) if e.contains("内存") => "declined",
        Err(e) => panic!("unexpected restore result {e}"),
        Ok(_) => "completed",
    };
    barrier(status);
    let d = snap.thaw_with_limit(ctx, 256 << 20)?;
    assert_eq!(before, spool.used_bytes());
    assert_same(&generate(4096, 2, 256, false), &d);
    println!("memory_recovery {mode} {status} {}", d.layers.len());
    Ok(())
}

fn partial_save(path: &Path, ctx: &Context, mode: &str) -> Result<()> {
    let dir = tempdir().unwrap();
    let target = dir.path().join("copy.mds");
    fs::copy(path, &target).unwrap();
    let (mut edited, stamp) = load_for_editing(&target, 256 << 20, ctx)?;
    let orig = edited.clone();
    edited.active_mut().pixels.row_mut(0,0,4096)[0] = [58597,19,117,79];
    let payload: Arc<[u8]> = (0..(2<<20)).map(|i: u32| i.wrapping_mul(47) as u8).collect();
    edited.assets.insert("added".into(), payload);
    let submit = |base: &Stamp| match mode {
        "save" => save(&target, &edited, Some(base), 2, ctx),
        "journal" => checkpoint_log(&target, &edited, Some(base), 2, ctx),
        "checkpoint" => checkpoint(&target, &edited, Some(base), 2, ctx),
        _ => unreachable!(),
    };
    barrier("start");
    let status = match submit(&stamp) {
        Err(e) if e.contains("内存") => "declined",
        Err(e) => panic!("unexpected save result {e}"),
        Ok(_) => "completed",
    };
    barrier(status);
    if status == "declined" {
        let (intact, base) = load_for_editing(&target, 256 << 20, ctx)?;
        assert_eq!(base.generation,1);
        assert_same(&orig,&intact);
        submit(&base)?;
    }
    let (d, after) = load_for_editing(&target, 256 << 20, ctx)?;
    assert_eq!(after.generation, 2);
    assert_same(&edited, &d);
    if mode == "save" {
        // The pressure barrier has now restored the address-space limit.
        // Compare decoded RGBA against a fresh normal render of the edit.
        let actual = image::load_from_memory(&preview(&target)?).unwrap().to_rgba8();
        let normal = thumbnail::render(&edited, ctx)?.unwrap();
        let expected = image::load_from_memory(&normal).unwrap().to_rgba8();
        assert_eq!(actual.dimensions(), (384, 384));
        assert_eq!(actual, expected);
    }
    println!("memory_recovery {mode} {status} {}", d.layers.len());
    Ok(())
}

#[test]
#[ignore = "requires the Linux pressure harness and a generated project"]
fn allocation_recovery() {
    let path = std::env::var("MD_PRESSURE_FILE").unwrap();
    let mode = std::env::var("MD_PRESSURE_MODE").unwrap();
    if mode == "seed" {
        let d = generate(4096, 2, 256, false);
        assert!(!Path::new(&path).exists());
        checkpoint(Path::new(&path), &d, None, 1, &Context::standalone()).unwrap();
        return;
    }
    let pool = Scheduler::new(1, 4, 256 << 20).unwrap();
    let saving = matches!(mode.as_str(), "save" | "journal" | "checkpoint");
    let packed = saving || matches!(mode.as_str(), "compact" | "undo");
    if packed { pool.set_parallel_limits(Some((128 << 20, 1))); }
    let path = Path::new(&path).to_owned();
    pool.submit(Priority::Interactive, 64 << 20, move |ctx| {
        assert_eq!(ctx.prefer_compact_tiles(), packed);
        if matches!(mode.as_str(),"undo"|"redo") {
            return transient_spool(&path,ctx,&mode);
        }
        if saving {
            return partial_save(&path,ctx,&mode);
        }
        barrier("start");
        let first = load_for_editing(&path, 256 << 20, ctx);
        let status = match first {
            Err(e) if e == BUDGET => "declined",
            Err(e) => panic!("unexpected pressure outcome {e}"),
            Ok(_) => "completed",
        };
        barrier(status);
        let (d, stamp) = load_for_editing(&path, 256 << 20, ctx)?;
        assert_eq!(stamp.generation, 1);
        let original = generate(4096, 2, 256, false);
        assert_same(&original, &d);
        println!("memory_recovery {mode} {status} {}", d.layers.len());
        Ok(())
    }).unwrap().join().unwrap();
}
