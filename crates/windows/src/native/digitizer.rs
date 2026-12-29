//! Decode Windows Ink packets in sample order. Keep pressure and tilt in
//! device space. Canvas transforms and user stabilization live in the studio.

use super::*;

#[derive(Default)]
pub(super) struct PenState {
    /// The handle is used only for equality here, never dereferenced or saved.
    direction: Option<(usize, f32)>,
    last_pen: Option<u64>,
}

#[derive(Clone, Copy)]
pub(super) struct Batch {
    pub mapping: Mapping,
    pub clock: Clock,
    pub msg: u32,
}

pub(super) struct Axes {
    source: Source,
    pressure: Option<u32>,
    barrel: bool,
    tx: Option<i32>,
    ty: Option<i32>,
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
    pub fn record(
        &mut self,
        batch: Batch,
        info: &POINTER_INFO,
        axes: Axes,
        pending: &mut Vec<Event>,
        contacts: &mut HashMap<u64, Pointer>,
    ) {
        let id = u64::from(info.pointerId);
        let flags = info.pointerFlags;
        let phase = phase(batch.msg, flags);
        let contact = matches!(phase, Phase::Down | Phase::Move);
        let pen = matches!(axes.source, Source::Pen | Source::Eraser);
        let previous = contacts.get(&id).copied();
        let time_us = batch.clock.sample(info);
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
                    pending.push(Event::Pointer(Pointer {
                        phase: Phase::Cancel,
                        pressure: 0.0,
                        buttons: 0,
                        time_us: time_us.max(p.time_us.saturating_add(1)),
                        ..*p
                    }));
                    false
                });
            } else if self.last_pen.is_some_and(|last| time_us.saturating_sub(last) < PALM_GUARD_US)
                || contacts.values().any(|p| matches!(p.source, Source::Pen | Source::Eraser))
            {
                return;
            }
        }
        if pen {
            self.last_pen = Some(time_us.max(self.last_pen.unwrap_or(0)));
        }
        let prev = previous.filter(|_| phase != Phase::Down);
        let tilt = |value: Option<i32>, fallback| {
            value.map_or(fallback, |degrees| (degrees.clamp(-90, 90) as f32).to_radians())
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
        push(pending, contacts, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(input: &mut Input, msg: u32, pen: &POINTER_PEN_INFO, source: Source) {
        let batch = Batch {
            clock: Clock { now_us: 1_000_000, now_ms: 1000 },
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
            if source == Source::Finger { Axes::basic(source) } else { Axes::pen(pen) },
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
        let Some(Event::Pointer(p)) = input.pending.last() else {
            panic!("missing packet")
        };
        *p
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
        assert!(matches!(&input.pending[1], Event::Pointer(p) if p.phase == Phase::Cancel));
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
