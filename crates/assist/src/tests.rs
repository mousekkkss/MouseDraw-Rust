use super::*;
#[test]
fn exact_edges_and_depth_for_small_constant_fields() {
    for task in Task::ALL {
        for (w, h) in [(1, 1), (6, 9), (129, 7)] {
            let mut d = Document::new(w, h, Depth::Sixteen).unwrap();
            let color = [321, 21777, 32993, 41117];
            d.active_mut()
                .pixels
                .blit([0, 0], [w, h], &vec![color; (w * h) as usize], w);
            let result = compute(&d, 1, task, 8 << 20, &Context::standalone()).unwrap();
            assert_eq!(result.dimensions(), [w * task.scale(), h * task.scale()]);
            for y in 0..result.height {
                for x in 0..result.width {
                    let c = result.active_layer().pixels.pixel(x, y);
                    assert!(
                        c.iter().zip(color).all(|(v, s)| v.abs_diff(s) <= 1),
                        "{task:?} {x},{y} {c:?}"
                    );
                }
            }
            assert!(result.metadata.is_empty() && result.assets.is_empty());
            assert_eq!(d.active_layer().pixels.pixel(0, 0), color);
        }
    }
}
#[test]
fn no_transparent_fringe_no_source_mutation_and_bounded_output() {
    let mut d = Document::new(31, 49, Depth::Eight).unwrap();
    d.active_mut().pixels.row_mut(15, 20, 31)[0] = [65535, 0, 0, 65535];
    d.active_mut().pixels.row_mut(16, 20, 31)[0] = [0, 65535, 0, 0];
    let ctx = Context::standalone();
    assert!(compute(&d, 1, Task::Double, 64, &ctx).is_err());
    assert!(compute(&d, 2, Task::Blur, 8 << 20, &ctx).is_err());
    assert!(Task::Double.working_bytes([65536, 1]).is_err());
    assert_eq!(
        Task::Double.working_bytes([6400, 4000]).unwrap() / 1024 / 1024,
        791
    );
    for op in [Task::Blur, Task::Double] {
        let r = compute(&d, 1, op, 8 << 20, &ctx).unwrap();
        let mut visible = 0;
        for (_, tile) in r.active_layer().pixels.iter() {
            for &px in tile.pixels().iter().filter(|p| p[3] > 0) {
                assert_eq!(&px[..3], &[65535, 0, 0]);
                assert_eq!(px[3] % 257, 0);
                visible += 1;
            }
        }
        assert!(visible > 1);
    }
    assert_eq!(d.active_layer().pixels.pixel(16, 20), [0, 65535, 0, 0]);
}
