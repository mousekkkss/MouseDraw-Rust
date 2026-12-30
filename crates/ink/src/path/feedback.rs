//! Front-end cost limits apply to temporary geometry only. The document
//! worker receives every physical point, including the real pen-up sample.
use super::{Dab,InkPoint,Motion,PreviewSampler};

#[cfg(test)]
mod tests;

fn allowance(count:u32, remaining:usize) -> impl FnMut()->bool {
    // Charge a whole possible particle group, even with zero flow or a
    // pressure controller reducing the count. Otherwise a long transparent
    // jump could still monopolize the caller without appending any dabs.
    let mut groups=remaining/count as usize;
    move || {
        if groups==0 {return false;}
        groups-=1;
        true
    }
}

impl PreviewSampler {
    /// Try to append an entire input interval to a bounded live overlay.
    /// On failure the caller can wait for the worker or retry this point
    /// after confirming earlier geometry. No partial contact, pickup or RNG
    /// advancement is exposed. `limit` includes dabs already in `out`.
    pub fn try_push_into(&mut self,point:InkPoint,out:&mut Vec<Dab>,limit:usize)->bool {
        let first=out.len();
        if first>limit || self.brush.independent_dual() {return false;}
        let saved=(self.motion,self.cursor,self.pull);
        let permit=allowance(self.brush.count,limit-first);
        if self.receive(point,out,permit) && out.len()<=limit {return true;}
        // Grouped smudges may also insert a copy of the previous down
        // mask. Its position is always at or after the current interval.
        out.truncate(first);
        (self.motion,self.cursor,self.pull)=saved;
        false
    }

    /// Close with the same bound. A large release can be the *only*
    /// displacement in an otherwise stationary stroke. Preserve the
    /// complete earlier prefix on overflow, including the original mask.
    pub fn try_finish_into(mut self,up:Option<InkPoint>,out:&mut Vec<Dab>,limit:usize)->bool {
        let first=out.len();
        if first>limit || self.brush.independent_dual() {return false;}
        if self.cursor.point.is_none() {return true;}
        let up=up.and_then(InkPoint::checked);
        if let Some(point)=up {
            self.motion.latest=Some(Motion::sensors(&self.brush,point));
        }
        let permit=allowance(self.brush.count,limit-first);
        if self.seal(out,up.is_none(),permit).is_some() && out.len()<=limit {return true;}
        out.truncate(first);
        false
    }
}
