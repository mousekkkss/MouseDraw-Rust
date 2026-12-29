//! Decode Windows Ink packets in sample order. Keep pressure and tilt in
//! device space. Canvas transforms and user stabilization live in the studio.

use super::*;

#[derive(Default)]
pub(super) struct PenState {
    /// The handle is used only for equality here, never dereferenced or saved.
    direction: Option<(usize, f32)>,
    last_pen: Option<u64>,
    // Only the last unmodified device sample for each live contact. The
    // studio's strictly increasing timestamps cannot identify an overlap.
    last_sample: HashMap<u64, Sample>,
}

#[derive(Clone, Copy)]
pub(super) struct Batch {
    pub mapping: Mapping,
    pub clock: Clock,
    pub msg: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Axes {
    source: Source,
    pressure: Option<u32>,
    barrel: bool,
    tx: Option<i32>,
    ty: Option<i32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Sample {
    frame: u32,
    ticks: u64,
    ms: u32,
    raw: [i32; 4],
    secondary: bool,
    axes: Axes,
}

impl Sample {
    fn new(info: &POINTER_INFO, axes: Axes) -> Self {
        Self {
            frame: info.frameId,
            ticks: info.PerformanceCount,
            ms: info.dwTime,
            raw: [
                info.ptPixelLocationRaw.x,
                info.ptPixelLocationRaw.y,
                info.ptHimetricLocationRaw.x,
                info.ptHimetricLocationRaw.y,
            ],
            secondary: info.pointerFlags & POINTER_FLAG_SECONDBUTTON != 0,
            axes,
        }
    }

    fn already_seen(self, row: &impl Packet) -> bool {
        let info = row.info();
        let older = if info.PerformanceCount != 0 && self.ticks != 0 {
            info.PerformanceCount < self.ticks
        } else {
            (info.dwTime.wrapping_sub(self.ms) as i32) < 0
        };
        // Several legitimate samples can share a millisecond. A change
        // only in pressure, tilt, or subpixel position still matters.
        older || self == Self::new(info, row.axes())
    }
}

impl Axes {
    pub fn basic(source: Source) -> Self {
        Self {
            source,
            pressure: None,
            barrel: false,
            tx: None,
            ty: None,
        }
    }

    pub fn pen(pen: &POINTER_PEN_INFO) -> Self {
        Self {
            source: if pen.penFlags & (PEN_FLAG_INVERTED | PEN_FLAG_ERASER) != 0 {
                Source::Eraser
            } else {
                Source::Pen
            },
            pressure: (pen.penMask & PEN_MASK_PRESSURE != 0).then_some(pen.pressure),
            barrel: pen.penFlags & PEN_FLAG_BARREL != 0,
            tx: (pen.penMask & PEN_MASK_TILT_X != 0).then_some(pen.tiltX),
            ty: (pen.penMask & PEN_MASK_TILT_Y != 0).then_some(pen.tiltY),
        }
    }

    pub fn touch(touch: &POINTER_TOUCH_INFO) -> Self {
        Self {
            pressure: (touch.touchMask & TOUCH_MASK_PRESSURE != 0).then_some(touch.pressure),
            ..Self::basic(Source::Finger)
        }
    }
}

fn phase(msg: u32, flags: u32) -> Phase {
    if flags & POINTER_FLAG_CANCELED != 0 {
        Phase::Cancel
    } else if msg == WM_POINTERLEAVE {
        Phase::Leave
    } else if msg == WM_POINTERENTER {
        Phase::Hover
    } else if flags & POINTER_FLAG_UP != 0 || msg == WM_POINTERUP {
        Phase::Up
    } else if flags & POINTER_FLAG_DOWN != 0 || msg == WM_POINTERDOWN {
        Phase::Down
    } else if flags & POINTER_FLAG_INCONTACT != 0 {
        Phase::Move
    } else {
        Phase::Hover
    }
}

impl PenState {
    pub fn reset_history(&mut self) {
        self.last_sample.clear();
    }

    pub fn history<T: Packet>(
        &mut self,
        batch: Batch,
        current: &POINTER_INFO,
        rows: &[T],
        pending: &mut Vec<Record>,
        contacts: &mut HashMap<u64, Pointer>,
    ) {
        let id = u64::from(current.pointerId);
        let Some(first) = rows
            .first()
            .filter(|row| row.info().pointerId == current.pointerId)
        else {
            // Metadata lookup failed. Preserve the real position and phase.
            let source = if current.pointerType == PT_TOUCH {
                Source::Finger
            } else {
                Source::Pen
            };
            let axes = Axes::basic(source);
            self.record(batch, current, axes, pending, contacts);
            self.remember(current, axes, contacts);
            return;
        };
        let mut count = 1;
        if matches!(batch.msg, WM_POINTERUPDATE | WM_POINTERUP)
            && let Some(last) = self.last_sample.get(&id).copied()
        {
            let terminal = batch.msg == WM_POINTERUP
                || first.info().pointerFlags & (POINTER_FLAG_UP | POINTER_FLAG_CANCELED) != 0;
            // The head owns the message transition. A lift may have exactly
            // the same coordinates and timestamp as the previous move.
            if !terminal && first.info().pointerFlags & POINTER_FLAG_DOWN != 0 {
                return;
            }
            let mut returns_to_previous = false;
            for row in &rows[1..] {
                let info = row.info();
                if info.pointerId != current.pointerId
                    || info.pointerFlags & POINTER_FLAG_INCONTACT == 0
                    || info.pointerFlags
                        & (POINTER_FLAG_DOWN | POINTER_FLAG_UP | POINTER_FLAG_CANCELED)
                        != 0
                {
                    break;
                }
                if last.already_seen(row) {
                    returns_to_previous = count > 1 && last == Sample::new(info, row.axes());
                    break;
                }
                count += 1;
            }
            // A high-rate path may return to the previous point in the same
            // coarse tick. Keep both ends when real samples were between them.
            if !terminal && !returns_to_previous && last.already_seen(first) {
                return;
            }
        }
        let movement = Batch {
            msg: WM_POINTERUPDATE,
            ..batch
        };
        for row in rows[1..count].iter().rev() {
            self.record(movement, row.info(), row.axes(), pending, contacts);
        }
        self.record(batch, first.info(), first.axes(), pending, contacts);
        self.remember(first.info(), first.axes(), contacts);
    }

    fn remember(&mut self, info: &POINTER_INFO, axes: Axes, contacts: &HashMap<u64, Pointer>) {
        let id = u64::from(info.pointerId);
        if contacts.contains_key(&id) {
            self.last_sample.insert(id, Sample::new(info, axes));
        } else {
            self.last_sample.remove(&id);
        }
    }

    pub fn record(
        &mut self,
        batch: Batch,
        info: &POINTER_INFO,
        axes: Axes,
        pending: &mut Vec<Record>,
        contacts: &mut HashMap<u64, Pointer>,
    ) {
        let id = u64::from(info.pointerId);
        let flags = info.pointerFlags;
        let phase = phase(batch.msg, flags);
        let contact = matches!(phase, Phase::Down | Phase::Move);
        let pen = matches!(axes.source, Source::Pen | Source::Eraser);
        let previous = contacts.get(&id).copied();
        let time_us = batch.clock.sample(info);
        let stamp = if info.PerformanceCount!=0 {
            Stamp::Counter(time_us)
        } else {
            Stamp::Tick(info.dwTime)
        };
        if previous.is_none() && matches!(phase, Phase::Move | Phase::Up | Phase::Cancel) {
            // Capture may start outside the client area, or the contact may
            // have been rejected as a palm. Never resume from a stray move.
            return;
        }
        if !pen && matches!(phase, Phase::Hover | Phase::Leave) {
            return;
        }
        if phase == Phase::Down {
            if pen {
                // Match the Android policy: clear any speculative finger
                // stroke and gesture before transferring ownership to a pen.
                contacts.retain(|_, p| {
                    if p.source != Source::Finger {
                        return true;
                    }
                    self.last_sample.remove(&p.id);
                    pending.push(Record::Pointer(Pointer {
                        phase: Phase::Cancel,
                        pressure: 0.0,
                        buttons: 0,
                        time_us: time_us.max(p.time_us.saturating_add(1)),
                        ..*p
                    },stamp));
                    false
                });
            } else if self
                .last_pen
                .is_some_and(|last| time_us.saturating_sub(last) < PALM_GUARD_US)
                || contacts
                    .values()
                    .any(|p| matches!(p.source, Source::Pen | Source::Eraser))
            {
                return;
            }
        }
        if pen {
            self.last_pen = Some(time_us.max(self.last_pen.unwrap_or(0)));
        }
        let prev = previous.filter(|_| phase != Phase::Down);
        let tilt = |value: Option<i32>, fallback| {
            value.map_or(fallback, |degrees| {
                (degrees.clamp(-90, 90) as f32).to_radians()
            })
        };
        let tx = tilt(axes.tx, prev.map_or(0.0, |p| p.tilt_x));
        let ty = tilt(axes.ty, prev.map_or(0.0, |p| p.tilt_y));
        let mut angle = 0.0;
        if pen {
            let device = info.sourceDevice as usize;
            if tx.hypot(ty) > 0.035 && !matches!(phase, Phase::Leave | Phase::Cancel) {
                angle = azimuth(tx, ty);
                self.direction = Some((device, angle));
            } else if let Some((last_device, last_angle)) = self.direction
                && last_device == device
            {
                // A near-upright stylus can alternate random quadrants when
                // one axis changes by a single degree. Preserve its heading.
                angle = last_angle;
            }
        }
        // Win32 specifies SECONDBUTTON for a pen with its barrel pressed.
        // THIRDBUTTON represents a mouse wheel; it cannot identify an eraser.
        let barrel = pen
            && !matches!(phase, Phase::Leave | Phase::Cancel)
            && (axes.barrel || flags & POINTER_FLAG_SECONDBUTTON != 0);
        let pressure = if contact {
            axes.pressure.map_or_else(
                || prev.map_or(1.0, |p| p.pressure),
                |value| value.min(1024) as f32 / 1024.0,
            )
        } else {
            0.0
        };
        let (x, y) = batch.mapping.point(info);
        let p = Pointer {
            id,
            source: axes.source,
            phase,
            x,
            y,
            pressure,
            tilt_x: tx,
            tilt_y: ty,
            azimuth: angle,
            time_us,
            buttons: u32::from(contact) | (u32::from(barrel) << 1),
        };
        push(pending, contacts, p,stamp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(input: &mut Input, msg: u32, pen: &POINTER_PEN_INFO, source: Source) {
        let batch = Batch {
            clock: Clock {
                now_us: 1_000_000,
                now_ms: 1000,
            },
            mapping: Mapping {
                origin: POINT { x: -100, y: 0 },
                x: None,
                y: None,
            },
            msg,
        };
        input.pen.record(
            batch,
            &pen.pointerInfo,
            if source == Source::Finger {
                Axes::basic(source)
            } else {
                Axes::pen(pen)
            },
            &mut input.pending,
            &mut input.contacts,
        );
    }

    fn packet(id: u32, time: u32) -> POINTER_PEN_INFO {
        let mut p = POINTER_PEN_INFO::empty();
        p.pointerInfo.pointerId = id;
        p.pointerInfo.dwTime = time;
        p.pointerInfo.ptPixelLocationRaw.x = -85;
        p.pointerInfo.pointerFlags = POINTER_FLAG_INCONTACT;
        p
    }

    fn last(input: &Input) -> Pointer {
        let Some(Record::Pointer(p,_)) = input.pending.last() else {
            panic!("missing packet")
        };
        *p
    }

    fn history(input: &mut Input, msg: u32, rows: &[POINTER_PEN_INFO]) {
        let batch = Batch {
            clock: Clock {
                now_us: 1_000_000,
                now_ms: 1000,
            },
            mapping: Mapping {
                origin: POINT { x: 0, y: 0 },
                x: None,
                y: None,
            },
            msg,
        };
        input.pen.history(
            batch,
            &rows[0].pointerInfo,
            rows,
            &mut input.pending,
            &mut input.contacts,
        );
    }

    fn pressure(time: u32, value: u32) -> POINTER_PEN_INFO {
        let mut row = packet(7, time);
        row.penMask = PEN_MASK_PRESSURE;
        row.pressure = value;
        row
    }

    #[test]
    fn raw_tick_is_not_incremented_when_several_pressure_changes_share_a_timestamp() {
        let mut input=Input::default();
        let down=pressure(730,100);
        let a=pressure(730,300);
        let b=pressure(730,800);
        let lift=pressure(731,0);
        history(&mut input,WM_POINTERDOWN,&[down]);
        history(&mut input,WM_POINTERUP,&[lift,b,a,down]);
        assert_eq!(input.pending.len(),4);
        for (i,record) in input.pending.iter().enumerate(){
            let Record::Pointer(p,stamp)=record else{panic!("unexpected interrupt");};
            let tick=if i==3{731}else{730};
            assert_eq!(*stamp,Stamp::Tick(tick));
            assert_eq!(stamp.age(751_000,751),Some((std::time::Duration::from_millis(u64::from(751-tick)),true)));
            assert_eq!(p.time_us,[730_000,730_001,730_002,731_000][i]);
        }
    }

    #[test]
    fn overlapping_history_keeps_same_tick_pressure_and_lift_in_order() {
        let mut input = Input::default();
        let down = pressure(20, 100);
        let a = pressure(21, 200);
        let b = pressure(21, 300);
        let c = pressure(21, 400);
        let d = pressure(22, 500);
        history(&mut input, WM_POINTERDOWN, &[down]);
        history(&mut input, WM_POINTERUPDATE, &[b, a, down]);
        history(&mut input, WM_POINTERUPDATE, &[b, a, down]);
        history(&mut input, WM_POINTERUP, &[d, d, c, b, a]);
        let points = input
            .pending
            .iter()
            .map(|e| {
                let Record::Pointer(p,_) = e else {
                    panic!("unexpected interruption")
                };
                (p.phase, (p.pressure * 1024.) as u32, p.time_us)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            points,
            [
                (Phase::Down, 100, 20_000),
                (Phase::Move, 200, 21_000),
                (Phase::Move, 300, 21_001),
                (Phase::Move, 400, 21_002),
                (Phase::Move, 500, 22_000),
                (Phase::Up, 0, 22_001),
            ]
        );
        assert!(input.contacts.is_empty());
        assert!(input.pen.last_sample.is_empty());
    }

    #[test]
    fn stale_history_cannot_resume_after_capture_loss_or_rewind_a_contact() {
        let mut input = Input::default();
        let a = pressure(101, 400);
        let mut b = pressure(101, 450);
        b.pointerInfo.PerformanceCount = 300;
        let mut old = pressure(101, 600);
        old.pointerInfo.PerformanceCount = 250;
        history(&mut input, WM_POINTERDOWN, &[a]);
        history(&mut input, WM_POINTERUPDATE, &[b]);
        history(&mut input, WM_POINTERUPDATE, &[old]);
        assert_eq!(input.pending.len(), 2);
        input.interrupt(Some(7));
        assert!(input.pen.last_sample.is_empty());
        let mut down = a;
        down.pointerInfo.pointerFlags |= POINTER_FLAG_DOWN;
        history(&mut input, WM_POINTERUPDATE, &[b, down]);
        assert!(matches!(input.pending.last(), Some(Record::Interrupted)));
        history(&mut input, WM_POINTERDOWN, &[down]);
        history(&mut input, WM_POINTERUP, &[down]);
        assert_eq!(last(&input).phase, Phase::Up);
    }

    #[test]
    fn incoming_loop_and_distinct_subpixels_survive_coarse_timestamps() {
        let mut input = Input::default();
        let a = pressure(30, 400);
        let mut b = a;
        b.pointerInfo.ptHimetricLocationRaw.y = 2;
        history(&mut input, WM_POINTERDOWN, &[a]);
        history(&mut input, WM_POINTERUPDATE, &[a, b, a]);
        assert_eq!(input.pending.len(), 3);
        history(&mut input, WM_POINTERUPDATE, &[a]);
        assert_eq!(input.pending.len(), 3);
        let mut c = a;
        c.pointerInfo.frameId = 1;
        history(&mut input, WM_POINTERUPDATE, &[c]);
        assert_eq!(input.pending.len(), 4);
    }

    #[test]
    fn barrel_masks_pressure_dropouts_and_upright_heading() {
        let mut input = Input::default();
        let mut pen = packet(4, 123);
        pen.penFlags = PEN_FLAG_BARREL;
        pen.penMask = PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        pen.pressure = 384;
        pen.tiltY = -30;
        record(&mut input, WM_POINTERDOWN, &pen, Source::Pen);
        let down = last(&input);
        assert_eq!(down.x, 15.0);
        assert_eq!(down.buttons, 3);
        assert_eq!(down.pressure, 0.375);
        assert!(down.azimuth < -1.5);
        pen.penMask &= !PEN_MASK_PRESSURE;
        pen.tiltX = 1;
        pen.tiltY = 0;
        pen.penFlags = 0;
        pen.pointerInfo.pointerFlags |= POINTER_FLAG_SECONDBUTTON;
        record(&mut input, WM_POINTERUPDATE, &pen, Source::Pen);
        let next = last(&input);
        assert_eq!(next.pressure, down.pressure);
        assert_eq!(next.azimuth, down.azimuth);
        assert!(next.time_us > down.time_us);
        assert_eq!(next.buttons, 3);
        pen.pointerInfo.pointerFlags = POINTER_FLAG_THIRDBUTTON;
        record(&mut input, WM_POINTERUP, &pen, Source::Pen);
        assert_eq!(last(&input).buttons, 0);
        assert_eq!(last(&input).pressure, 0.0);
    }

    #[test]
    fn pen_preempts_palm_without_allowing_orphan_moves_to_resume() {
        let mut input = Input::default();
        let finger = packet(3, 10);
        record(&mut input, WM_POINTERDOWN, &finger, Source::Finger);
        let mut pen = packet(4, 12);
        pen.penFlags = PEN_FLAG_INVERTED;
        record(&mut input, WM_POINTERDOWN, &pen, Source::Pen);
        assert!(matches!(&input.pending[1], Record::Pointer(p,_) if p.phase == Phase::Cancel));
        assert_eq!(last(&input).source, Source::Eraser);
        record(&mut input, WM_POINTERUPDATE, &finger, Source::Finger);
        assert_eq!(input.pending.len(), 3);
        pen.penFlags = 0;
        record(&mut input, WM_POINTERUP, &pen, Source::Pen);
        assert_eq!(last(&input).source, Source::Eraser);
        record(&mut input, WM_POINTERDOWN, &packet(7, 80), Source::Finger);
        assert!(input.contacts.is_empty());
        record(&mut input, WM_POINTERDOWN, &packet(8, 200), Source::Finger);
        assert!(input.contacts.contains_key(&8));
    }

    #[test]
    fn explicit_cancel_wins_over_up_and_hover_never_paints() {
        let mut input = Input::default();
        let mut pen = packet(5, 17);
        pen.penMask = PEN_MASK_PRESSURE;
        pen.pressure = 4000;
        record(&mut input, WM_POINTERENTER, &pen, Source::Pen);
        assert_eq!(last(&input).pressure, 0.0);
        assert_eq!(last(&input).buttons, 0);
        record(&mut input, WM_POINTERDOWN, &pen, Source::Pen);
        assert_eq!(last(&input).pressure, 1.0);
        pen.pointerInfo.pointerFlags |= POINTER_FLAG_CANCELED;
        record(&mut input, WM_POINTERUP, &pen, Source::Pen);
        assert_eq!(last(&input).phase, Phase::Cancel);
        assert_eq!(last(&input).buttons, 0);
        assert!(input.contacts.is_empty());
    }
}
