//! Optional diagnostic evidence from the actual brush draw callback.
//! This answers "did the render pass encode the overlay?" It cannot
//! determine which fragments survived clipping, blending or scan-out.
use std::{
    cell::RefCell,
    marker::PhantomData,
    rc::Rc,
    sync::{Arc,atomic::{AtomicUsize,Ordering}},
};

#[derive(Default)]
struct Counts{
    through:AtomicUsize,
    predictions:AtomicUsize,
    draws:AtomicUsize,
}

/// One in-memory receipt per observed contact. No pointer identity or image
/// data crosses the boundary between the application and the renderer.
#[derive(Clone,Default)]
pub struct Signal(Arc<Counts>);

#[derive(Default,Debug,Clone,Copy,PartialEq,Eq)]
pub struct Evidence{
    pub through:usize,
    pub predictions:usize,
    pub draws:usize,
}

#[derive(Clone)]
pub(crate) struct Mark{
    signal:Signal,
    through:usize,
    predictions:usize,
}
thread_local!{
    static BUILDING:RefCell<Option<Mark>>=const{RefCell::new(None)};
}

/// Capture only calls made by this painter on this thread. The frame may
/// be prepared on a different thread, so draw callbacks own their receipts.
#[must_use]
pub struct Scope{
    previous:Option<Mark>,
    _local:PhantomData<Rc<()>>,
}
impl Drop for Scope{
    fn drop(&mut self){
        BUILDING.with(|slot|slot.replace(self.previous.take()));
    }
}
impl Signal{
    /// `through` counts input points actually associated with the last
    /// observed dab. A prediction-only overlay must supply zero here.
    pub fn enter(&self,through:usize,predictions:usize)->Scope{
        let mark=Mark{signal:self.clone(),through,predictions};
        let previous=BUILDING.with(|slot|slot.replace(Some(mark)));
        Scope{previous,_local:PhantomData}
    }
    /// Inspect and clear after synchronous command encoding for this frame.
    /// There is no GPU fence or readback.
    pub fn take(&self)->Evidence{
        Evidence{
            draws:self.0.draws.swap(0,Ordering::Acquire),
            through:self.0.through.swap(0,Ordering::Relaxed),
            predictions:self.0.predictions.swap(0,Ordering::Relaxed),
        }
    }
}
pub(crate) fn capture()->Option<Mark>{
    BUILDING.with(|slot|slot.borrow().clone())
}
impl Mark{
    pub(crate) fn encoded(&self){
        let s=&self.signal.0;
        s.through.fetch_max(self.through,Ordering::Relaxed);
        s.predictions.fetch_add(self.predictions,Ordering::Relaxed);
        s.draws.fetch_add(1,Ordering::Release);
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]
    fn nested_painters_and_skipped_callbacks_do_not_manufacture_feedback(){
        let a=Signal::default();
        let b=Signal::default();
        assert!(capture().is_none());
        let (first,second,last)={
            let _outer=a.enter(12,1);
            let first=capture().unwrap();
            let second={
                let _inner=b.enter(0,3);
                capture().unwrap()
            };
            (first,second,capture().unwrap())
        };
        assert!(capture().is_none());
        assert_eq!(a.take(),Evidence::default());
        assert_eq!(b.take(),Evidence::default());
        second.encoded();
        assert_eq!(b.take(),Evidence{through:0,predictions:3,draws:1});
        drop(last);
        first.encoded();
        assert_eq!(a.take(),Evidence{through:12,predictions:1,draws:1});
        assert_eq!(a.take(),Evidence::default());
    }
}
