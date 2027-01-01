use super::*;
#[path = "../../../../output/src/tests/address.rs"]
mod address;

#[test]
#[ignore = "Linux RLIMIT_AS in a fresh proof process"]
fn proof_refusal() {
    address::isolated("interchange::proof::reserve::proof_refusal", "proof", 16 << 20, || {
        let mut out = Limited { file: Cursor::new(vec![]), cap: 32 << 20 };
        // Model a legal sparse seek before a header rewrite. No large
        // caller-owned slice is needed to exercise the backing allocation.
        let position = (16 << 20) - 1;
        out.seek(SeekFrom::Start(position)).unwrap();
        assert!(out.write_all(&[7]).is_err());
        assert_eq!(out.file.position(), position);
        assert!(out.file.get_ref().is_empty());
        out.rewind().unwrap();
        out.write_all(&[3, 5]).unwrap();
        assert_eq!(out.file.get_ref(), &[3, 5]);
    });
}

#[test]
#[ignore = "record the old capacity overshoot separately from process failure"]
fn proof_growth() {
    // Same ratio as the Windows 448 MiB proof job, scaled down 1024x.
    let cap = (448 << 10) / 6;
    let mut out = Limited { file: Cursor::new(vec![9; 64 << 10]), cap };
    out.seek(SeekFrom::End(0)).unwrap();
    out.write_all(&[7]).unwrap();
    let capacity = out.file.get_ref().capacity();
    println!("\noutput_pressure {}", serde_json::json!({
        "case": "proof_growth", "limit": cap, "capacity": capacity,
        "len": out.file.get_ref().len(), "arch": std::env::consts::ARCH,
    }));
    assert!(capacity <= cap || address::baseline());
    out.seek(SeekFrom::Start(cap as u64 - 1)).unwrap();
    out.write_all(&[1]).unwrap();
    assert!(out.write_all(&[2]).is_err());
    assert_eq!(out.file.get_ref().len(), cap);
    assert_eq!(out.file.get_ref()[64 << 10], 7);
    assert_eq!(out.file.get_ref()[cap - 1], 1);
}
