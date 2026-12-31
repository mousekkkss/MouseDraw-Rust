//! Isolated synthetic process. The parent changes only its child's soft
//! address-space limit, after the scheduler and the test runner are ready.
use super::*;

fn barrier(kind: &str) {
    println!("memory_barrier {kind}");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "resume");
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
    if mode == "compact" { pool.set_parallel_limits(Some((128 << 20, 1))); }
    let path = Path::new(&path).to_owned();
    pool.submit(Priority::Interactive, 64 << 20, move |ctx| {
        assert_eq!(ctx.prefer_compact_tiles(), mode == "compact");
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
