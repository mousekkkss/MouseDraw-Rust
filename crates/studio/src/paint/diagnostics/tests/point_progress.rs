//! Isolated synthetic clocks and packet prefixes. No sleeping or adapter.
use super::*;
use crate::paint::pacing::Work;

fn receipt(received:Instant)->Sample{
    // Check that worker progress is not backdated to the device clock.
    Sample{received,device:received.checked_sub(Duration::from_micros(12))}
}

#[test]
fn joined_lift_keeps_both_publication_times_and_one_queue_interval_per_packet() {
    let mut monitor = Monitor::default();
    monitor.begin();
    let origin = Instant::now();
    let at = |us| origin + Duration::from_micros(us);
    let session = monitor.session().unwrap();
    let row = &mut session.stats.lanes[0];
    let mut track = Contact::new(73, 7, Source::Pen);
    track.receive(row, Phase::Down, 1, receipt(at(1)));
    for (through, received) in [(2, 10), (3, 12), (4, 17), (5, 20)] {
        track.receive(row, Phase::Move, through, receipt(at(received)));
    }
    track.receive(row, Phase::Up, 5, receipt(at(30)));
    session.tracks.push_back(track);
    monitor.work(73, Work { submitted: at(2), started: at(4), lift_suffix: None },
                 at(8), 0..1, false);
    let session = monitor.session().unwrap();
    session.tracks.front_mut().unwrap().adopt(&mut session.stats.lanes[0],
        1, 1, None, true, at(8), at(9));
    monitor.work(73, Work { submitted: at(14), started: at(40), lift_suffix: Some((3, at(31))) },
                 at(45), 1..5, true);
    let session = monitor.session().unwrap();
    let row = &mut session.stats.lanes[0];
    session.tracks.front_mut().unwrap().adopt(row, 5, 2, Some(true), true, at(45), at(47));
    // Dispatch delays are 1, 4, 2, 14 and 11 us. The up has its own timer.
    assert_eq!((row.point_dispatch.n, row.point_dispatch.us(50), row.point_dispatch.max), (5, Some(4), 14));
    assert_eq!((row.point_start.n, row.point_start.us(50), row.point_start.max), (5, Some(23), 30));
    assert_eq!((row.point_worker.n, row.point_adoption.n, row.point_progress_dropped), (5, 5, 0));
    assert_eq!((row.batch_queue.n, row.batch_queue.max, row.batch_points_max), (2, 26, 4));
    assert_eq!((row.worker_batches, row.batch_compute.n, row.batch_seal_compute.n), (2, 2, 1));
    assert_eq!((row.lift_worker.n, row.lift_worker.max), (1, 15));
}

#[test]
fn joined_lift_uses_log_indices_for_equal_receipts_and_rejects_invalid_suffix_clocks() {
    let origin = Instant::now();
    let at = |us| origin + Duration::from_micros(us);
    for (published, n, max) in [(17, 2, 7), (11, 1, 2), (21, 1, 2)] {
        let mut t = Contact::new(2, 1, Source::Pen);
        let mut row = Lane::default();
        t.receive(&mut row, Phase::Down, 1, receipt(at(10)));
        t.receive(&mut row, Phase::Move, 2, receipt(at(10)));
        let work = Work { submitted: at(12), started: at(20), lift_suffix: Some((1, at(published))) };
        t.progress.dispatched(&mut row, &(0..2), work, at(24));
        assert_eq!((row.point_dispatch.n, row.point_start.n, row.point_dispatch.max), (n, n, max));
    }
}

#[test]
fn owner_hold_and_worker_queue_have_independent_clocks_even_with_a_previous_preview() {
    let mut t = Contact::new(11, 1, Source::Pen);
    let mut row = Lane::default();
    let origin = Instant::now();
    let at = |us| origin + Duration::from_micros(us);
    let work = |sent, started| Work { submitted: at(sent), started: at(started), lift_suffix: None };
    t.receive(&mut row, Phase::Down, 1, receipt(at(2)));
    t.receive(&mut row, Phase::Move, 3, receipt(at(8)));
    t.receive(&mut row, Phase::Move, 4, receipt(at(10)));
    t.outstanding.clear();
    t.progress.dispatched(&mut row, &(0..3), work(11, 15), at(22));
    t.adopt(&mut row, 3, 9, None, true, at(22), at(25));
    assert_eq!((row.point_dispatch.n, row.point_dispatch.max), (2, 9));
    assert_eq!((row.point_start.n, row.point_start.max), (2, 13));
    assert_eq!((row.point_worker.n, row.point_worker.max), (2, 20));
    t.progress.dispatched(&mut row, &(0..3), work(27, 28), at(29));
    t.progress.dispatched(&mut row, &(3..3), work(31, 31), at(31));
    t.progress.dispatched(&mut row, &(3..4), work(36, 34), at(39));
    assert_eq!((row.point_dispatch.n, row.point_start.n), (2, 2));
    t.progress.dispatched(&mut row, &(3..4), work(41, 48), at(54));
    t.adopt(&mut row, 4, 10, Some(true), true, at(54), at(57));
    assert_eq!((row.point_dispatch.n, row.point_dispatch.max), (3, 31));
    assert_eq!((row.point_start.n, row.point_start.max), (3, 38));
    assert_eq!((row.point_worker.n, row.point_adoption.max), (3, 47));
}

#[test]
fn preview_first_clean_prefix_and_replays_do_not_change_worker_samples(){
    let mut track=Contact::new(45,3,Source::Pen);
    let mut row=Lane::default();
    let origin=Instant::now();
    let at=|us|origin+Duration::from_micros(us);
    track.receive(&mut row,Phase::Down,1,receipt(at(0)));
    track.receive(&mut row,Phase::Move,2,receipt(at(2)));
    track.receive(&mut row,Phase::Move,2,receipt(at(3)));
    assert_eq!(row.raw_merged,1);
    // Simulate earlier preview receipts draining the presentation queue.
    track.outstanding.clear();
    track.adopt(&mut row,2,4,None,false,at(20),at(23));
    assert_eq!((row.point_worker.n,row.point_worker.max),(2,20));
    assert_eq!((row.point_adoption.n,row.point_adoption.max),(2,23));
    assert_eq!((row.point_clean_batch,row.point_dirty_batch),(2,0));
    // A synthetic interpolated point has no separate user receipt.
    track.receive(&mut row,Phase::Move,4,receipt(at(30)));
    track.receive(&mut row,Phase::Up,4,receipt(at(32)));
    for n in [1,2,3] {
        track.adopt(&mut row,n,4,None,true,at(35),at(36));
    }
    assert_eq!(row.point_worker.n,2);
    track.adopt(&mut row,4,5,None,true,at(70),at(84));
    track.adopt(&mut row,4,6,Some(true),false,at(90),at(98));
    track.present(&mut row,at(112),Some((3,6)));
    assert_eq!(row.worker_points,4);
    assert_eq!((row.point_worker.n,row.point_adoption.n),(3,3));
    assert_eq!((row.point_worker.us(50),row.point_worker.us(95)),(Some(20),Some(40)));
    assert_eq!((row.point_adoption.us(50),row.point_adoption.us(95)),(Some(23),Some(54)));
    assert_eq!((row.point_dirty_batch,row.point_clean_batch,row.point_progress_dropped),(1,2,0));
    assert_eq!((row.motion.n,row.motion.max,row.lift_worker.max),(1,82,58));
}

#[test]
fn a_clean_batch_can_advance_the_worker_without_advancing_presentation(){
    let mut t=Contact::new(6,2,Source::Mouse);
    let mut q=Lane::default();
    let origin=Instant::now();
    let at=|ms|origin+Duration::from_millis(ms);
    t.receive(&mut q,Phase::Down,1,receipt(at(0)));
    t.adopt(&mut q,1,1,None,true,at(1),at(2));
    t.present(&mut q,at(3),Some((2,1)));
    t.receive(&mut q,Phase::Move,2,receipt(at(4)));
    t.adopt(&mut q,2,1,None,false,at(5),at(6));
    t.present(&mut q,at(9),Some((2,1)));
    assert_eq!((q.point_worker.n,q.point_worker.max,q.point_adoption.max),(2,1000,2000));
    assert_eq!((q.point_dirty_batch,q.point_clean_batch,q.motion.n),(1,1,0));
    t.receive(&mut q,Phase::Move,3,receipt(at(49)));
    t.adopt(&mut q,3,2,Some(true),true,at(50),at(51));
    t.present(&mut q,at(54),Some((2,2)));
    assert_eq!((q.point_worker.n,q.point_adoption.n,q.point_progress_dropped),(3,3,0));
    assert_eq!((q.point_worker.max,q.point_adoption.max,q.motion.max),(1000,2000,50_000));
    assert_eq!((q.motion.n,q.raw_no_frame),(2,0));
}

#[test]
fn preview_drain_and_worker_progress_have_separate_limits_and_retirement_counts(){
    let mut monitor=Monitor::default();
    monitor.begin();
    let session=monitor.session().unwrap();
    let mut t=Contact::new(9,2,Source::Finger);
    let q=&mut session.stats.lanes[3];
    let start=Instant::now();
    for i in 1..=WAITERS+7 {
        let phase=if i==1 {Phase::Down}else{Phase::Move};
        let sample=receipt(start+Duration::from_micros(i as u64));
        assert!(!t.receive(q,phase,i,sample));
        t.outstanding.clear();
    }
    assert_eq!((q.point_progress_peak,q.pending_high,q.point_progress_dropped),(WAITERS,1,7));
    let at=start+Duration::from_millis(1);
    t.adopt(q,1,1,None,true,at,at);
    assert_eq!((q.point_worker.n,q.point_worker.max),(1,999));
    session.tracks.push_back(t);
    monitor.cancel(9);
    let session=monitor.session().unwrap();
    let mut t=Contact::new(10,2,Source::Finger);
    t.receive(&mut session.stats.lanes[3],Phase::Down,1,receipt(at));
    session.tracks.push_back(t);
    session.stop();
    let report=session.report();
    let lane=&report["aggregate"]["lanes"][3];
    assert_eq!(lane["point_progress_dropped"],WAITERS as u64+7);
    assert_eq!(lane["point_dirty_batch"],1);
    assert_eq!(lane["point_clean_batch"],0);
    assert_eq!(lane["point_worker"]["n"],1);
    assert_eq!(lane["point_adoption"]["n"],1);
    assert_eq!(report["aggregate"]["operations"]["dropped_observations"],1);
    assert_eq!(report["individual_point_ink_verified"],false);
}

#[test]
fn invalid_clock_evidence_never_produces_only_one_half_of_a_timing_pair(){
    let mut t=Contact::new(1,1,Source::Pen);
    let mut q=Lane::default();
    let a=Instant::now();
    let b=a+Duration::from_millis(2);
    t.receive(&mut q,Phase::Down,1,receipt(b));
    t.adopt(&mut q,1,1,None,true,a,b);
    t.receive(&mut q,Phase::Move,2,receipt(a));
    t.adopt(&mut q,2,1,None,false,b,a);
    t.receive(&mut q,Phase::Move,3,receipt(b));
    t.adopt(&mut q,3,1,Some(false),false,b,b);
    t.present(&mut q,b,Some((1,1)));
    assert_eq!((q.point_worker.n,q.point_adoption.n,q.point_progress_dropped),(1,1,2));
    assert_eq!((q.point_dirty_batch,q.point_clean_batch),(0,1));
    assert_eq!(q.raw_no_frame,2);
}
