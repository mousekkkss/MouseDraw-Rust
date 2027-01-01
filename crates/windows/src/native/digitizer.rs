//! Decode Windows Ink packets in sample order. Keep pressure and tilt in
//! device space. Canvas transforms and user stabilization live in the studio.

use super::*;
use std::collections::VecDeque;
use windows_sys::Win32::UI::Controls::POINTER_DEVICE_INFO;

const BROAD_GUARD_US:u64=700_000;
const WORKBENCH_GUARD_US:u64=360_000;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum Palm {
    #[default]
    Auto,
    Workbench,
    Studio,
    Off,
}

#[derive(Default)]
pub(super) struct PenState {
    /// The handle is used only for equality here, never dereferenced or saved.
    direction: Option<(usize, f32)>,
    // Distinguish proximity from tip contact. Hover cannot indefinitely
    // extend the rejection window for an ordinary navigation finger.
    last_pen: Option<u64>,
    last_contact: Option<u64>,
    last_sample: HashMap<u64, Tail>,
    replacement: Option<(u64, ContactTime)>,
    palm: Palm,
}

/// A fresh DOWN with the previous contact still open is exceptional. Do
/// not infer a contact boundary from position, pressure or a missing clock.
#[derive(Clone,Copy)]
struct ContactTime{
    ticks:u64,
    ms:u32,
}
impl ContactTime{
    fn compare(self,info:&POINTER_INFO)->Option<std::cmp::Ordering>{
        if self.ticks!=0 && info.PerformanceCount!=0 {
            return Some(info.PerformanceCount.cmp(&self.ticks));
        }
        if self.ms==0 || info.dwTime==0 {return None;}
        let delta=info.dwTime.wrapping_sub(self.ms) as i32;
        (delta!=i32::MIN).then(||delta.cmp(&0))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Batch {
    pub mapping: Mapping,
    pub clock: Clock,
    pub msg: u32,
    pub dpi: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Axes {
    source: Source,
    pressure: Option<u32>,
    barrel: bool,
    tx: Option<i32>,
    ty: Option<i32>,
    contact_size: [u32;2],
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

/// A shared tick can contain A→B→A. Keeping only the final A would lose
/// B if the next history omits its starting anchor. Keep a small exact
/// suffix only on shared ticks. Normal high-resolution packets allocate
/// no history storage, and a repeated batch remains idempotent.
struct Tail{
    head:Sample,
    prior:VecDeque<Sample>,
    // Identity of the contact's initiating device, never dereferenced.
    device:usize,
}
impl Tail{
    const LIMIT:usize=64;

    fn new(head:Sample,device:usize)->Self{Self{head,prior:VecDeque::new(),device}}
    fn append(&mut self,next:Sample){
        if self.head==next{return;}
        let shared=if next.ticks!=0&&self.head.ticks!=0{next.ticks==self.head.ticks}
            else{next.ms==self.head.ms};
        if shared{
            if self.prior.len()==Self::LIMIT{self.prior.pop_back();}
            self.prior.push_front(self.head);
        }else{
            self.prior.clear();
        }
        self.head=next;
    }

    // Both buffers are newest first. For A -> B -> A -> C within one
    // coarse tick, the A nearest C may be a *return*, not the overlap.
    // Require its older neighbours to agree before dropping the suffix.
    // The first matching suffix is the longest verifiable one.
    fn unseen<T:Packet>(&self,rows:&[T])->usize {
        let same=|r:&T|self.head==Sample::new(r.info(),r.axes());
        let Some(oldest)=rows.last() else{return 0;};
        let time=oldest.info();
        if self.head.ticks!=0 && time.PerformanceCount!=0 {
            if self.head.ticks!=time.PerformanceCount{return rows.len();}
        } else if self.head.ms!=time.dwTime {
            return rows.len();
        }
        if rows.len()==1{return usize::from(!same(oldest));}
        let mut adjacent=false;
        for (i,row) in rows.iter().enumerate(){
            let matched=same(row);
            // Do not restart a comparison at every copy of an unchanged
            // sample. A different axis, frame or raw position ends the run.
            if matched && !adjacent && self.matches_prior(&rows[i+1..]){return i;}
            adjacent=matched;
        }
        rows.len()
    }
    fn matches_prior(&self,rows:&[impl Packet])->bool{
        let mut prior=self.prior.iter();
        let mut previous=self.head;
        for row in rows {
            let sample=Sample::new(row.info(),row.axes());
            if sample==previous{continue;}
            let Some(&known)=prior.next() else{return self.prior.len()==Self::LIMIT;};
            if sample!=known{return false;}
            previous=sample;
        }
        true
    }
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

    fn older(self, info: &POINTER_INFO) -> bool {
        if info.PerformanceCount != 0 && self.ticks != 0 {
            info.PerformanceCount < self.ticks
        } else {
            (info.dwTime.wrapping_sub(self.ms) as i32) < 0
        }
    }

    fn fresh_contact(self,info:&POINTER_INFO)->bool{
        use std::cmp::Ordering;
        if info.pointerFlags & POINTER_FLAG_DOWN==0 || info.pointerFlags & POINTER_FLAG_INCONTACT==0
            || (self.frame!=0 && info.frameId==self.frame) {
            return false;
        }
        let last=ContactTime{ticks:self.ticks,ms:self.ms};
        match last.compare(info){
            Some(Ordering::Less)=>false,
            Some(Ordering::Greater)=>true,
            // Equal/coarse clocks need independent proof that Windows
            // reported a new pointer in a different input frame.
            Some(Ordering::Equal)|None=>info.pointerFlags & POINTER_FLAG_NEW!=0
                && self.frame!=0 && info.frameId!=0,
        }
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
            contact_size:[0;2],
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
            contact_size:[0;2],
        }
    }

    pub fn touch(touch: &POINTER_TOUCH_INFO) -> Self {
        let r=touch.rcContactRaw;
        let contact_size=if touch.touchMask&TOUCH_MASK_CONTACTAREA!=0&&r.right>r.left&&r.bottom>r.top{
            [r.right.abs_diff(r.left),r.bottom.abs_diff(r.top)]
        }else{[0;2]};
        Self {
            pressure: (touch.touchMask & TOUCH_MASK_PRESSURE != 0).then_some(touch.pressure),
            contact_size,
            ..Self::basic(Source::Finger)
        }
    }
    fn broad(self,dpi:u32)->bool{
        // Match the two-axis Android test, measured in logical pixels.
        let [w,h]=self.contact_size;
        dpi!=0 && u64::from(w.max(h))*96>=144*u64::from(dpi)&&u64::from(w.min(h))*96>=96*u64::from(dpi)
    }
    fn workbench_broad(self,dpi:u32)->bool {
        let [w,h]=self.contact_size;
        if dpi==0 || w==0 || h==0 {return false;}
        // Compare in physical units without rounding to whole logical
        // pixels. A malformed full-range RECT can exceed a u64 area.
        let scale=u128::from(dpi);
        u128::from(w.min(h))*96 > 34*scale
            || u128::from(w)*u128::from(h)*96*96 > 1450*scale*scale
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

// Called only for an otherwise convincing replacement with a *different*
// pointer ID. Never infer single-pen capability from the UI's current owner.
#[cold]
fn device_contacts(info: &POINTER_INFO) -> Option<u16> {
    #[cfg(test)]
    match info.sourceDevice as usize {
        tests::SINGLE_PEN | tests::OTHER_PEN => return Some(1),
        tests::MULTI_PEN => return Some(2),
        tests::UNKNOWN_PEN => return None,
        tests::ZERO_CONTACTS => return Some(0),
        _ => {}
    }
    // SAFETY: This is a plain output record. Use only the handle of the
    // current Win32 message. Removal between calls just fails the lookup.
    let mut device: POINTER_DEVICE_INFO = unsafe { mem::zeroed() };
    let found = unsafe { GetPointerDevice(info.sourceDevice, &mut device) };
    (found != 0 && device.device == info.sourceDevice).then_some(device.maxActiveContacts)
}

impl PenState {
    pub(super) fn touch_policy(&mut self,profile:u8,palm:bool){
        self.palm=match (profile,palm){
            (0,true)=>Palm::Auto,
            (1,true)=>Palm::Workbench,
            (2,true)=>Palm::Studio,
            (0..=2,false)=>Palm::Off,
            _=>return,
        };
    }

    pub(super) fn reset_device(&mut self){
        *self=Self{palm:self.palm,..Self::default()};
    }

    fn reject_broad(&self,phase:Phase,time_us:u64,axes:Axes,dpi:u32)->bool{
        let Some(last)=self.last_pen else{return false;};
        match self.palm {
            Palm::Auto => time_us.saturating_sub(last)<BROAD_GUARD_US && axes.broad(dpi),
            Palm::Workbench => phase==Phase::Down && time_us>=last
                && time_us-last<WORKBENCH_GUARD_US && axes.workbench_broad(dpi),
            Palm::Studio|Palm::Off => false,
        }
    }

    fn touch_delay(&self,time_us:u64)->bool {
        matches!(self.palm,Palm::Auto|Palm::Studio)
            && self.last_contact.is_some_and(|last|time_us.saturating_sub(last)<PALM_GUARD_US)
    }

    fn stale(&self, info: &POINTER_INFO) -> bool {
        self.last_sample.get(&u64::from(info.pointerId))
            .is_some_and(|tail| tail.head.older(info))
    }

    // Evaluate before treating a non-contact update as a missing lift.
    // Explicit cancellation, leave and up must always reach their owners.
    pub(super) fn stale_hover(&self, msg: u32, info: &POINTER_INFO) -> bool {
        msg == WM_POINTERUPDATE
            && info.pointerFlags & (POINTER_FLAG_INCONTACT | POINTER_FLAG_UP | POINTER_FLAG_CANCELED) == 0
            && self.stale(info)
    }

    pub fn reset_history(&mut self) {
        self.last_sample.clear();
        self.replacement=None;
    }

    fn reentry(&self, current: &POINTER_INFO, contacts: &HashMap<u64, Pointer>) -> Option<(u64, std::cmp::Ordering)> {
        let required = POINTER_FLAG_NEW | POINTER_FLAG_PRIMARY | POINTER_FLAG_DOWN | POINTER_FLAG_INCONTACT;
        if current.pointerType != PT_PEN || contacts.len() != 1
            || current.sourceDevice as usize == 0 || current.pointerFlags & required != required
            || current.frameId == 0 {
            return None;
        }
        let (&owner, point) = contacts.iter().next()?;
        if owner == u64::from(current.pointerId) || !matches!(point.source, Source::Pen | Source::Eraser) {
            return None;
        }
        let tail = self.last_sample.get(&owner)?;
        let last = tail.head;
        if tail.device != current.sourceDevice as usize || last.frame == 0 || last.frame == current.frameId {
            return None;
        }
        let order = ContactTime { ticks: last.ticks, ms: last.ms }.compare(current)?;
        if order.is_eq() || device_contacts(current) != Some(1) { return None; }
        Some((owner, order))
    }

    /// Input from newest to oldest. Only the adjacent same-pointer run
    /// of real contact movement can precede a missing-lift interruption.
    /// Return the hover separately so neither its coordinates nor its
    /// pressure can enter the stroke being ended by the caller.
    pub(super) fn before_hover(
        &mut self,batch:Batch,current:&POINTER_INFO,rows:&[POINTER_PEN_INFO],
        pending:&mut Vec<Record>,contacts:&mut HashMap<u64,Pointer>,
    )->Option<POINTER_PEN_INFO>{
        let (head,tail)=rows.split_first()?;
        let id=current.pointerId;
        let tip=&head.pointerInfo;
        if tip.pointerId!=id || phase(batch.msg,tip.pointerFlags)!=Phase::Hover {
            return None;
        }
        let mut newer=tip;
        let mut count=0;
        for row in tail {
            let info=&row.pointerInfo;
            if info.pointerId!=id || phase(batch.msg,info.pointerFlags)!=Phase::Move
                || Sample::new(info,Axes::pen(row)).older(newer)
            {break;}
            count+=1;
            newer=info;
        }
        if count!=0 && contacts.contains_key(&u64::from(id)){
            self.history(batch,&tail[0].pointerInfo,&tail[..count],pending,contacts);
        }
        Some(*head)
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
        if batch.msg==WM_POINTERDOWN && phase(batch.msg,current.pointerFlags)==Phase::Down{
            let previous = if current.pointerType==PT_PEN && contacts.get(&id)
                .is_some_and(|p|matches!(p.source,Source::Pen|Source::Eraser)){
                // A duplicated notification must not cut the stroke. With
                // multiple owners a global interruption would also end the
                // wrong pointer; leave those captures to their own messages.
                if contacts.len()!=1 || !self.last_sample.get(&id)
                    .is_some_and(|tail|tail.head.fresh_contact(current)){return;}
                Some(id)
            } else if let Some((owner, order)) = self.reentry(current, contacts) {
                // A delayed DOWN of the retired ID must not recreate it.
                // Otherwise a later capture-loss would also end the new pen.
                if order.is_lt() { return; }
                Some(owner)
            } else {
                None
            };
            if let Some(owner) = previous {
                contacts.remove(&owner);
                self.last_sample.remove(&owner);
                pending.push(Record::Interrupted);
                self.replacement=Some((id,ContactTime{ticks:current.PerformanceCount,ms:current.dwTime}));
            }else if self.replacement.is_some_and(|(owner,_)|owner==id){
                self.replacement=None;
            }
            self.last_sample.remove(&id);
        }else if let Some((owner,start))=self.replacement && owner==id
            && matches!(phase(batch.msg,current.pointerFlags),Phase::Up|Phase::Cancel)
            && start.compare(current)==Some(std::cmp::Ordering::Less){
            // Older than the replacement DOWN, not merely older than the
            // latest MOVE. A late lift within this stroke still reaches it.
            return;
        }
        let Some(first) = rows
            .first()
            .filter(|row| row.info().pointerId == current.pointerId)
        else {
            // Metadata lookup failed. Preserve the real position and phase.
            if phase(batch.msg, current.pointerFlags) == Phase::Move && self.stale(current) {
                return;
            }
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
            && let Some(tail) = self.last_sample.get(&id)
        {
            let last=tail.head;
            let terminal = batch.msg == WM_POINTERUP
                || first.info().pointerFlags & (POINTER_FLAG_UP | POINTER_FLAG_CANCELED) != 0;
            // The head owns the message transition. A lift may have exactly
            // the same coordinates and timestamp as the previous move.
            if !terminal && (first.info().pointerFlags & POINTER_FLAG_DOWN != 0
                || last.older(first.info())) {
                return;
            }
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
                if last.older(info) {
                    break;
                }
                count += 1;
            }
            // The head of a terminal packet is never part of the overlap.
            let keep=usize::from(terminal);
            count=keep+tail.unseen(&rows[keep..count]);
            if count==0{return;}
        }
        let movement = Batch {
            msg: WM_POINTERUPDATE,
            ..batch
        };
        for row in rows[1..count].iter().rev() {
            self.record(movement, row.info(), row.axes(), pending, contacts);
            self.remember(row.info(),row.axes(),contacts);
        }
        self.record(batch, first.info(), first.axes(), pending, contacts);
        self.remember(first.info(), first.axes(), contacts);
    }

    fn remember(&mut self, info: &POINTER_INFO, axes: Axes, contacts: &HashMap<u64, Pointer>) {
        let id = u64::from(info.pointerId);
        if contacts.contains_key(&id) {
            let next=Sample::new(info,axes);
            self.last_sample.entry(id).and_modify(|tail|tail.append(next))
                .or_insert_with(||Tail::new(next,info.sourceDevice as usize));
        } else {
            self.last_sample.remove(&id);
            if self.replacement.is_some_and(|(owner,_)|owner==id){
                self.replacement=None;
            }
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
        let mut phase = phase(batch.msg, flags);
        let pen = matches!(axes.source, Source::Pen | Source::Eraser);
        let previous = contacts.get(&id).copied();
        let time_us = batch.clock.sample(info);
        let stamp = if info.PerformanceCount!=0 {
            Stamp::Counter(time_us)
        } else {
            Stamp::Tick(info.dwTime)
        };
        if matches!(phase, Phase::Up | Phase::Cancel) && let Some(last) = previous && self.stale(info) {
            // A late terminal packet still ends the contact. Do not connect
            // its old position to the final sample, or change the remembered
            // heading with stale tilt. Keep the real receipt clock for metrics.
            push(pending, contacts, Pointer {
                phase,
                pressure: 0.0,
                buttons: 0,
                ..last
            }, stamp);
            return;
        }
        if previous.is_none() && matches!(phase, Phase::Move | Phase::Up | Phase::Cancel) {
            // Capture may start outside the client area, or the contact may
            // have been rejected as a palm. Never resume from a stray move.
            return;
        }
        if !pen && matches!(phase, Phase::Hover | Phase::Leave) {
            return;
        }
        if !pen&&matches!(phase,Phase::Down|Phase::Move)
            && self.reject_broad(phase,time_us,axes,batch.dpi){
            if phase==Phase::Down{return;}
            phase=Phase::Cancel;
        }
        let contact = matches!(phase, Phase::Down | Phase::Move);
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
                        time_us: contact_us(p.time_us,time_us),
                        ..*p
                    },stamp));
                    false
                });
            } else if self.touch_delay(time_us)
                || contacts
                    .values()
                    .any(|p| matches!(p.source, Source::Pen | Source::Eraser))
            {
                return;
            }
        }
        if pen {
            self.last_pen = Some(time_us.max(self.last_pen.unwrap_or(0)));
            if !matches!(phase,Phase::Hover|Phase::Leave){
                self.last_contact=Some(time_us.max(self.last_contact.unwrap_or(0)));
            }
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
            dpi:96,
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
            dpi:96,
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

    fn ink_contact(time:u32,frame:u32,flags:u32,force:u32)->POINTER_PEN_INFO{
        let mut row=pressure(time,force);
        row.pointerInfo.pointerType=PT_PEN;
        row.pointerInfo.frameId=frame;
        row.pointerInfo.pointerFlags=flags;
        row
    }

    // Inert identifiers for a single-contact pen, another such digitizer,
    // and one supporting simultaneous pens. Never pass these to Win32.
    pub(super) const SINGLE_PEN: usize = 0x1100;
    pub(super) const OTHER_PEN: usize = 0x1200;
    pub(super) const MULTI_PEN: usize = 0x1300;
    pub(super) const UNKNOWN_PEN: usize = 0x1400;
    pub(super) const ZERO_CONTACTS: usize = 0x1500;

    fn device_pen(device: usize, id: u32, time: u32, frame: u32, flags: u32, force: u32) -> POINTER_PEN_INFO {
        let mut row = ink_contact(time, frame, flags, force);
        row.pointerInfo.sourceDevice = device as _;
        row.pointerInfo.pointerId = id;
        row.pointerInfo.ptPixelLocationRaw.x = if id == 7 { time as i32 } else { 440 + time as i32 };
        row
    }

    #[test]
    fn single_pen_with_new_pointer_id_seals_the_old_tail_before_the_next_down() {
        let mut input = Input::default();
        let down = POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN | POINTER_FLAG_NEW | POINTER_FLAG_PRIMARY;
        let pen = |id, time, frame, flags, force| device_pen(SINGLE_PEN, id, time, frame, flags, force);
        history(&mut input, WM_POINTERDOWN, &[pen(7, 10, 1, down, 500)]);
        history(&mut input, WM_POINTERUPDATE, &[pen(7, 20, 2, POINTER_FLAG_INCONTACT, 600)]);
        // Re-entry after a missed UP/LEAVE/CAPTURECHANGED can use a new ID.
        let mut fresh = pen(8, 40, 4, down, 300);
        fresh.penFlags = PEN_FLAG_INVERTED;
        history(&mut input, WM_POINTERDOWN, &[fresh]);
        assert!(matches!(input.pending.get(2), Some(Record::Interrupted)));
        assert_eq!(input.contacts.len(), 1);
        assert!(input.contacts.contains_key(&8) && !input.pen.last_sample.contains_key(&7));
        // Late rows from the old ID must not steal the replacement's tail.
        history(&mut input, WM_POINTERDOWN, &[pen(7, 10, 1, down, 500)]);
        input.interrupt(Some(7));
        history(&mut input, WM_POINTERUPDATE, &[pen(7, 25, 3, POINTER_FLAG_INCONTACT, 700)]);
        history(&mut input, WM_POINTERUP, &[pen(7, 30, 3, POINTER_FLAG_UP, 0)]);
        history(&mut input, WM_POINTERUPDATE, &[pen(8, 50, 5, POINTER_FLAG_INCONTACT, 860)]);
        history(&mut input, WM_POINTERUP, &[pen(8, 60, 6, POINTER_FLAG_UP, 0)]);
        assert_eq!(input.pending.len(), 6);
        for (index, id, phase, source, x, force) in [
            (0, 7, Phase::Down, Source::Pen, 10., 500.),
            (1, 7, Phase::Move, Source::Pen, 20., 600.),
            (3, 8, Phase::Down, Source::Eraser, 480., 300.),
            (4, 8, Phase::Move, Source::Eraser, 490., 860.),
            (5, 8, Phase::Up, Source::Eraser, 500., 0.),
        ] {
            let Record::Pointer(p, _) = &input.pending[index] else { panic!("missing pointer at {index}") };
            assert_eq!((p.id, p.phase, p.source, p.x, p.pressure), (id, phase, source, x, force / 1024.));
        }
        assert!(input.contacts.is_empty() && input.pen.last_sample.is_empty());
    }

    #[test]
    fn ambiguous_new_pointer_ids_never_interrupt_another_pen() {
        let down = POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN | POINTER_FLAG_NEW | POINTER_FLAG_PRIMARY;
        for (old, new, time, frame, flags) in [
            (SINGLE_PEN, OTHER_PEN, 40, 4, down),
            (MULTI_PEN, MULTI_PEN, 40, 4, down),
            (UNKNOWN_PEN, UNKNOWN_PEN, 40, 4, down),
            (ZERO_CONTACTS, ZERO_CONTACTS, 40, 4, down),
            (0, 0, 40, 4, down),
            (SINGLE_PEN, SINGLE_PEN, 0, 4, down),
            (SINGLE_PEN, SINGLE_PEN, 9, 4, down),
            (SINGLE_PEN, SINGLE_PEN, 10, 4, down),
            (SINGLE_PEN, SINGLE_PEN, 40, 0, down),
            (SINGLE_PEN, SINGLE_PEN, 40, 1, down),
            (SINGLE_PEN, SINGLE_PEN, 40, 4, down & !POINTER_FLAG_NEW),
            (SINGLE_PEN, SINGLE_PEN, 40, 4, down & !POINTER_FLAG_PRIMARY),
        ] {
            let mut input = Input::default();
            history(&mut input, WM_POINTERDOWN, &[device_pen(old, 7, 10, 1, down, 500)]);
            history(&mut input, WM_POINTERDOWN, &[device_pen(new, 8, time, frame, flags, 600)]);
            assert!(input.contacts.contains_key(&7));
            assert!(!input.pending.iter().any(|r| matches!(r, Record::Interrupted)));
        }
        let mut input = Input::default();
        for (device, id) in [(SINGLE_PEN, 7), (OTHER_PEN, 9), (SINGLE_PEN, 8)] {
            history(&mut input, WM_POINTERDOWN, &[device_pen(device, id, 10 * id, id, down, 500)]);
        }
        assert!(input.contacts.contains_key(&7) && input.contacts.contains_key(&9));
        assert!(!input.pending.iter().any(|r| matches!(r, Record::Interrupted)));
    }

    #[test]
    fn omitted_lift_before_a_fresh_eraser_down_cannot_join_strokes_or_lose_the_new_tail(){
        let mut input=Input::default();
        let down=POINTER_FLAG_INCONTACT|POINTER_FLAG_DOWN;
        let a=ink_contact(10,1,down,500);
        let b=ink_contact(20,2,POINTER_FLAG_INCONTACT,600);
        history(&mut input,WM_POINTERDOWN,&[a]);
        history(&mut input,WM_POINTERUPDATE,&[b]);
        history(&mut input,WM_POINTERDOWN,&[a]);
        history(&mut input,WM_POINTERDOWN,&[ink_contact(20,3,down,800)]);
        assert_eq!(input.pending.len(),2);

        let mut fresh=ink_contact(40,4,down,300);
        fresh.penFlags=PEN_FLAG_INVERTED;
        fresh.pointerInfo.ptPixelLocationRaw.x=480;
        history(&mut input,WM_POINTERDOWN,&[fresh]);
        assert!(matches!(&input.pending[2],Record::Interrupted));
        assert_eq!((last(&input).phase,last(&input).source),(Phase::Down,Source::Eraser));
        assert_eq!(last(&input).x,480.);
        for flags in [POINTER_FLAG_UP,POINTER_FLAG_CANCELED]{
            history(&mut input,WM_POINTERUP,&[ink_contact(32,3,flags,0)]);
        }
        history(&mut input,WM_POINTERDOWN,&[fresh]);
        assert_eq!(input.pending.len(),4);
        let mut next=ink_contact(40,5,POINTER_FLAG_INCONTACT,860);
        next.pointerInfo.ptPixelLocationRaw.x=480;
        history(&mut input,WM_POINTERUPDATE,&[next]);
        assert_eq!(last(&input).pressure,860./1024.);
        assert_eq!(last(&input).source,Source::Eraser);
        next.pointerInfo.dwTime=60;
        next.pointerInfo.frameId=6;
        next.pointerInfo.ptPixelLocationRaw.x=520;
        history(&mut input,WM_POINTERUPDATE,&[next]);
        // Late, but still inside the new contact: finish at the last real
        // sample rather than ignoring the lift or connecting back to -85.
        history(&mut input,WM_POINTERUP,&[ink_contact(52,7,POINTER_FLAG_UP,0)]);
        let end=last(&input);
        assert_eq!((end.phase,end.source,end.x,end.pressure),(Phase::Up,Source::Eraser,520.,0.));
        assert_eq!(input.pending.len(),7);
        assert!(input.contacts.is_empty() && input.pen.replacement.is_none());
    }

    #[test]
    fn new_down_needs_real_clock_progress_or_a_new_pointer_in_a_distinct_frame(){
        let down=POINTER_FLAG_INCONTACT|POINTER_FLAG_DOWN;
        let sample=|row:&POINTER_PEN_INFO|Sample::new(&row.pointerInfo,Axes::pen(row));
        let no_clock=ink_contact(0,1,down,300);
        let mut b=ink_contact(0,2,down,780);
        assert!(!sample(&no_clock).fresh_contact(&b.pointerInfo));
        b.pointerInfo.pointerFlags|=POINTER_FLAG_NEW;
        assert!(sample(&no_clock).fresh_contact(&b.pointerInfo));
        b.pointerInfo.frameId=1;
        assert!(!sample(&no_clock).fresh_contact(&b.pointerInfo));
        b.pointerInfo.frameId=0;
        assert!(!sample(&no_clock).fresh_contact(&b.pointerInfo));
        let mut old=ink_contact(u32::MAX-6,70,down,520);
        let mut next=ink_contact(5,71,down,310);
        assert!(sample(&old).fresh_contact(&next.pointerInfo));
        old.pointerInfo.PerformanceCount=91_000;
        next.pointerInfo.PerformanceCount=90_999;
        assert!(!sample(&old).fresh_contact(&next.pointerInfo));
        next.pointerInfo.PerformanceCount=91_001;
        assert!(sample(&old).fresh_contact(&next.pointerInfo));
        next.pointerInfo.pointerFlags=POINTER_FLAG_INCONTACT;
        assert!(!sample(&old).fresh_contact(&next.pointerInfo));
    }

    #[test]
    fn missing_lift_drains_last_real_pressures_once_before_hover() {
        let mut input=Input::default();
        let start=pressure(50,400);
        let mut a=pressure(51,512);
        a.pointerInfo.ptPixelLocationRaw.x=33;
        let mut b=pressure(51,768);
        b.pointerInfo.ptPixelLocationRaw.x=36;
        b.penMask|=PEN_MASK_TILT_X;
        b.tiltX=29;
        let mut hover=pressure(53,1024);
        hover.pointerInfo.pointerFlags=0;
        hover.pointerInfo.ptPixelLocationRaw.x=710;
        let batch=Batch{
            clock:Clock{now_us:1_000_000,now_ms:1000},
            mapping:Mapping{origin:POINT{x:0,y:0},x:None,y:None},
            dpi:96,msg:WM_POINTERUPDATE,
        };
        history(&mut input,WM_POINTERDOWN,&[start]);
        history(&mut input,WM_POINTERUPDATE,&[a,start]);
        let head=input.pen.before_hover(batch,&hover.pointerInfo,&[hover,b,a,start],
            &mut input.pending,&mut input.contacts);
        assert_eq!(input.pending.len(),3);
        assert_eq!((last(&input).x,last(&input).pressure),(36.,0.75));
        assert_eq!(last(&input).tilt_x,29_f32.to_radians());
        input.interrupt(Some(7));
        history(&mut input,WM_POINTERUPDATE,head.as_slice());
        assert_eq!(input.pending.len(),5);
        assert!(matches!(&input.pending[3],Record::Interrupted));
        assert_eq!((last(&input).phase,last(&input).x,last(&input).pressure),(Phase::Hover,710.,0.));
        assert!(input.contacts.is_empty() && input.pen.last_sample.is_empty());
    }

    #[test]
    fn hover_recovery_never_crosses_a_boundary_or_another_pointer() {
        let batch=Batch{
            clock:Clock{now_us:1_000_000,now_ms:1000},
            mapping:Mapping{origin:POINT{x:0,y:0},x:None,y:None},
            dpi:96,msg:WM_POINTERUPDATE,
        };
        let mut hover=pressure(80,0);
        hover.pointerInfo.pointerFlags=0;
        for (flags,id,time) in [
            (0,7,70),(POINTER_FLAG_UP,7,70),(POINTER_FLAG_DOWN,7,70),
            (POINTER_FLAG_CANCELED,7,70),(POINTER_FLAG_INCONTACT,8,70),
            (POINTER_FLAG_INCONTACT,7,81)
        ] {
            let mut input=Input::default();
            history(&mut input,WM_POINTERDOWN,&[pressure(20,400)]);
            let mut boundary=pressure(time,500);
            boundary.pointerInfo.pointerFlags=flags;
            boundary.pointerInfo.pointerId=id;
            let rows=[hover,boundary,pressure(60,710)];
            let result=input.pen.before_hover(batch,&hover.pointerInfo,&rows,&mut input.pending,&mut input.contacts);
            assert!(result.is_some());
            assert_eq!(input.pending.len(),1);
            assert!(input.pen.before_hover(batch,&hover.pointerInfo,&[],&mut input.pending,&mut input.contacts).is_none());
        }
    }

    #[test]
    fn delayed_lift_keeps_last_position_and_tool_with_the_original_clock_for_metrics() {
        for cancel in [false, true] {
            let mut input = Input::default();
            let mut point = pressure(90, 512);
            point.penFlags = PEN_FLAG_INVERTED;
            point.penMask |= PEN_MASK_TILT_Y;
            point.tiltY = 40;
            point.pointerInfo.ptPixelLocationRaw.x = 206;
            point.pointerInfo.ptPixelLocationRaw.y = 174;
            history(&mut input, WM_POINTERDOWN, &[point]);
            let contact = last(&input);
            let mut lift = pressure(87, 170);
            lift.penFlags = PEN_FLAG_BARREL;
            lift.penMask |= PEN_MASK_TILT_X;
            lift.tiltX = -45;
            lift.pointerInfo.pointerFlags = if cancel { POINTER_FLAG_CANCELED } else { POINTER_FLAG_UP };
            assert!(!input.pen.stale_hover(WM_POINTERUPDATE, &lift.pointerInfo));
            history(&mut input, WM_POINTERUP, &[lift]);
            let end = last(&input);
            assert_eq!(end.phase, if cancel { Phase::Cancel } else { Phase::Up });
            assert_eq!(end.source, Source::Eraser);
            assert_eq!((end.x, end.y, end.time_us), (contact.x, contact.y, contact.time_us));
            assert_eq!((end.tilt_y, end.azimuth), (contact.tilt_y, contact.azimuth));
            assert_eq!((end.pressure, end.buttons), (0., 0));
            assert!(matches!(input.pending.last(), Some(Record::Pointer(_, Stamp::Tick(87)))));
            assert!(input.contacts.is_empty() && input.pen.last_sample.is_empty());
        }
    }

    #[test]
    fn old_proximity_cannot_preempt_a_contact_but_newer_hover_and_same_tick_lift_work() {
        let mut input = Input::default();
        let mut p = pressure(31, 512);
        p.pointerInfo.PerformanceCount = 1000;
        history(&mut input, WM_POINTERDOWN, &[p]);
        let mut hover = p.pointerInfo;
        hover.pointerFlags = 0;
        hover.PerformanceCount = 990;
        assert!(input.pen.stale_hover(WM_POINTERUPDATE, &hover));
        assert!(!input.pen.stale_hover(WM_POINTERLEAVE, &hover));
        hover.PerformanceCount = 1010;
        assert!(!input.pen.stale_hover(WM_POINTERUPDATE, &hover));
        p.pointerInfo.pointerFlags = POINTER_FLAG_UP;
        p.pointerInfo.ptPixelLocationRaw.x = 133;
        history(&mut input, WM_POINTERUP, &[p]);
        assert_eq!((last(&input).phase, last(&input).x), (Phase::Up, 133.));
        let mut down = pressure(2, 650);
        history(&mut input, WM_POINTERDOWN, &[down]);
        down.pointerInfo.pointerFlags = 0;
        down.pointerInfo.dwTime = u32::MAX;
        assert!(input.pen.stale_hover(WM_POINTERUPDATE, &down.pointerInfo));
        down.pointerInfo.dwTime = 4;
        assert!(!input.pen.stale_hover(WM_POINTERUPDATE, &down.pointerInfo));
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
            assert_eq!(p.time_us,[730_000,730_000,730_000,731_000][i]);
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
                (Phase::Move, 300, 21_000),
                (Phase::Move, 400, 21_000),
                (Phase::Move, 500, 22_000),
                (Phase::Up, 0, 22_000),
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
    fn same_tick_return_without_an_anchor_keeps_motion_and_pressure_once(){
        let mut input=Input::default();
        let a=pressure(312,240);
        let mut b=a;
        b.pointerInfo.ptHimetricLocationRaw.x+=1;
        let c=pressure(312,672);
        history(&mut input,WM_POINTERDOWN,&[a]);
        history(&mut input,WM_POINTERUPDATE,&[a,b]);
        assert_eq!(input.pending.len(),3);
        history(&mut input,WM_POINTERUPDATE,&[a,b]);
        history(&mut input,WM_POINTERUPDATE,&[a,b,a]);
        assert_eq!(input.pending.len(),3);
        history(&mut input,WM_POINTERUPDATE,&[a,c]);
        history(&mut input,WM_POINTERUPDATE,&[a,c]);
        assert_eq!(input.pending.len(),5);
        let Record::Pointer(p,_)=&input.pending[3]else{panic!("missing pressure")};
        assert_eq!(p.pressure,672./1024.);
        assert_eq!(last(&input).pressure,240./1024.);
        history(&mut input,WM_POINTERUP,&[a]);
        assert_eq!(input.pending.len(),6);
        assert_eq!(last(&input).phase,Phase::Up);
        assert!(input.pen.last_sample.is_empty());
    }

    #[test]
    fn a_mid_history_return_is_not_the_boundary_even_when_the_clock_does_not_advance(){
        for (x,force) in [(115,300),(100,675),(115,675)] {
            let mut a=pressure(440,300);
            a.pointerInfo.ptPixelLocationRaw.x=100;
            let mut b=pressure(440,force);
            b.pointerInfo.ptPixelLocationRaw.x=x;
            let mut c=pressure(440,425);
            c.pointerInfo.ptPixelLocationRaw.x=120;
            // Forward order A -> B -> A -> C. The last row can be an
            // ordinary move, or arrive with the lift as its coalesced tail.
            for terminal in [false,true]{
                let mut input=Input::default();
                history(&mut input,WM_POINTERDOWN,&[a]);
                if !terminal {
                    history(&mut input,WM_POINTERUPDATE,&[c,a,b,a]);
                    history(&mut input,WM_POINTERUPDATE,&[c,a,b,a]);
                    assert_eq!(input.pending.len(),4);
                }
                let mut lift=c;
                lift.pointerInfo.pointerFlags=POINTER_FLAG_UP;
                history(&mut input,WM_POINTERUP,&[lift,c,a,b,a]);
                let delivered=input.pending.iter().map(|record|{
                    let Record::Pointer(p,Stamp::Tick(440))=record else{panic!("unexpected transition")};
                    assert_eq!(p.time_us,440_000);
                    (p.phase,p.x,(p.pressure*1024.) as u32)
                }).collect::<Vec<_>>();
                assert_eq!(delivered,[
                    (Phase::Down,100.,300),
                    (Phase::Move,x as f32,force),
                    (Phase::Move,100.,300),
                    (Phase::Move,120.,425),
                    (Phase::Up,120.,0),
                ]);
                assert!(input.contacts.is_empty() && input.pen.last_sample.is_empty());
            }
        }
    }

    #[test]
    fn repeated_anchor_without_an_intervening_sample_does_not_double_stamp(){
        let mut input=Input::default();
        let a=pressure(221,350);
        let b=pressure(221,550);
        history(&mut input,WM_POINTERDOWN,&[a]);
        history(&mut input,WM_POINTERUPDATE,&[a,a]);
        history(&mut input,WM_POINTERUPDATE,&[b,a,a]);
        history(&mut input,WM_POINTERUPDATE,&[b,a,a]);
        history(&mut input,WM_POINTERUP,&[b,b,b]);
        assert_eq!(input.pending.len(),3);
        assert_eq!(last(&input).phase,Phase::Up);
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
        assert_eq!(next.time_us,down.time_us);
        assert_eq!(next.buttons, 3);
        pen.pointerInfo.pointerFlags = POINTER_FLAG_THIRDBUTTON;
        record(&mut input, WM_POINTERUP, &pen, Source::Pen);
        assert_eq!(last(&input).buttons, 0);
        assert_eq!(last(&input).pressure, 0.0);
    }

    #[test]
    fn profile_switching_keeps_the_original_auto_window_and_pen_ownership() {
        for (profile,guard,delayed) in [(0,true,true),(1,true,false),(2,true,true),(0,false,false),(2,false,false)] {
            let mut input=Input::default();
            input.pen.touch_policy(profile,guard);
            record(&mut input,WM_POINTERDOWN,&packet(4,10),Source::Pen);
            record(&mut input,WM_POINTERDOWN,&packet(8,12),Source::Finger);
            assert!(!input.contacts.contains_key(&8));
            record(&mut input,WM_POINTERUP,&packet(4,15),Source::Pen);
            record(&mut input,WM_POINTERDOWN,&packet(9,154),Source::Finger);
            assert_eq!(input.contacts.contains_key(&9),!delayed);
            record(&mut input,WM_POINTERDOWN,&packet(10,155),Source::Finger);
            assert!(input.contacts.contains_key(&10));
            record(&mut input,WM_POINTERDOWN,&packet(5,157),Source::Pen);
            assert_eq!(input.contacts.len(),1);
            assert!(input.contacts.contains_key(&5));
        }
    }

    #[test]
    fn workbench_requires_real_axes_and_never_evicts_a_moving_finger() {
        let mut state=PenState::default();
        state.touch_policy(1,true);
        state.last_pen=Some(1234);
        let finger=|size| Axes{contact_size:size,..Axes::basic(Source::Finger)};
        let broad=finger([35,35]);
        assert!(state.reject_broad(Phase::Down,361_233,broad,96));
        assert!(!state.reject_broad(Phase::Down,361_234,broad,96));
        assert!(!state.reject_broad(Phase::Move,1235,broad,96));
        assert!(!state.reject_broad(Phase::Down,1235,broad,192));
        assert!(state.reject_broad(Phase::Down,1235,finger([70,70]),192));
        assert!(!finger([50,29]).workbench_broad(96));
        assert!(finger([29,51]).workbench_broad(96));
        assert!(!finger([34,34]).workbench_broad(96));
        assert!(!finger([u32::MAX,0]).workbench_broad(96));
        assert!(!finger([u32::MAX,u32::MAX]).workbench_broad(0));
        assert!(finger([u32::MAX,u32::MAX]).workbench_broad(96));
        let large=finger([300,300]);
        state.touch_policy(2,true);
        assert!(!state.reject_broad(Phase::Down,1235,large,96));
        state.touch_policy(0,true);
        assert!(state.reject_broad(Phase::Move,1235,large,96));
        state.touch_policy(0,false);
        assert!(!state.reject_broad(Phase::Down,1235,large,96));
    }

    #[test]
    fn a_focus_reset_retires_samples_but_preserves_the_device_preference() {
        let mut input=Input::default();
        input.pen.touch_policy(1,true);
        record(&mut input,WM_POINTERDOWN,&packet(4,10),Source::Pen);
        assert!(input.pen.last_contact.is_some());
        input.message(std::ptr::null_mut(),WM_KILLFOCUS,0,0);
        assert_eq!(input.pen.palm,Palm::Workbench);
        assert!(input.contacts.is_empty() && input.pen.last_pen.is_none() && input.pen.last_contact.is_none());
        input.pen.touch_policy(7,true);
        assert_eq!(input.pen.palm,Palm::Workbench);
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
    fn pen_hover_keeps_normal_navigation_available_without_accepting_broad_contacts(){
        let mut input=Input::default();
        record(&mut input,WM_POINTERENTER,&packet(4,10),Source::Pen);
        record(&mut input,WM_POINTERDOWN,&packet(7,11),Source::Finger);
        assert!(input.contacts.contains_key(&7));
        record(&mut input,WM_POINTERDOWN,&packet(4,12),Source::Pen);
        assert!(!input.contacts.contains_key(&7));
        record(&mut input,WM_POINTERUP,&packet(4,20),Source::Pen);
        let mut hover=packet(4,158);
        hover.pointerInfo.pointerFlags=0;
        record(&mut input,WM_POINTERUPDATE,&hover,Source::Pen);
        record(&mut input,WM_POINTERDOWN,&packet(7,159),Source::Finger);
        assert!(!input.contacts.contains_key(&7));
        record(&mut input,WM_POINTERDOWN,&packet(7,160),Source::Finger);
        record(&mut input,WM_POINTERLEAVE,&packet(4,161),Source::Pen);
        record(&mut input,WM_POINTERDOWN,&packet(8,162),Source::Finger);
        assert!(input.contacts.contains_key(&7)&&input.contacts.contains_key(&8));
        let mut touch=POINTER_TOUCH_INFO::empty();
        touch.touchMask=TOUCH_MASK_CONTACTAREA;
        touch.rcContactRaw=RECT{left:0,top:0,right:196,bottom:144};
        let broad=Axes::touch(&touch);
        assert!(broad.broad(96));
        assert!(!broad.broad(192));
        touch.touchMask=0;
        assert!(!Axes::touch(&touch).broad(96));
        let mut batch=Batch{
            clock:Clock{now_us:1_000_000,now_ms:1000},
            mapping:Mapping{origin:POINT{x:0,y:0},x:None,y:None},
            dpi:96,msg:WM_POINTERDOWN,
        };
        input.pen.record(batch,&packet(9,163).pointerInfo,broad,&mut input.pending,&mut input.contacts);
        assert!(!input.contacts.contains_key(&9));
        batch.msg=WM_POINTERUPDATE;
        input.pen.record(batch,&packet(8,164).pointerInfo,broad,&mut input.pending,&mut input.contacts);
        assert_eq!(last(&input).phase,Phase::Cancel);
        assert!(!input.contacts.contains_key(&8));
        assert!(input.contacts.contains_key(&7));
        batch.msg=WM_POINTERDOWN;
        input.pen.record(batch,&packet(9,861).pointerInfo,broad,&mut input.pending,&mut input.contacts);
        assert!(input.contacts.contains_key(&9));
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
