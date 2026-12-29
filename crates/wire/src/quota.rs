//! Queue slots cap tiny messages. Byte permits remain attached in flight,
//! including incomplete frames and decoded data still waiting for the UI.

use crate::{Event, MAX_MESSAGE, WireResult};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const PER_PEER: usize = MAX_MESSAGE + MAX_MESSAGE / 2;
pub const GLOBAL: usize = 3 * MAX_MESSAGE;
pub const SLOTS: usize = 32;

#[derive(Clone)]
pub struct Quota {
    slots: Arc<Semaphore>,
    peer: Arc<Semaphore>,
    global: Arc<Semaphore>,
}

pub struct Hold {
    _slot: OwnedSemaphorePermit,
    _peer: OwnedSemaphorePermit,
    _global: OwnedSemaphorePermit,
}

impl Quota {
    pub fn new(global: &Arc<Semaphore>) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(SLOTS)),
            peer: Arc::new(Semaphore::new(PER_PEER)),
            global: Arc::clone(global),
        }
    }

    pub fn try_acquire(&self, size: usize) -> Option<Hold> {
        let n = u32::try_from(size.max(1)).ok()?;
        Some(Hold {
            _slot: self.slots.clone().try_acquire_owned().ok()?,
            _peer: self.peer.clone().try_acquire_many_owned(n).ok()?,
            _global: self.global.clone().try_acquire_many_owned(n).ok()?,
        })
    }

    pub async fn acquire(&self, size: usize) -> WireResult<Hold> {
        let n = u32::try_from(size.max(1)).map_err(|_| "消息长度超限")?;
        Ok(Hold {
            _slot: self
                .slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| "接收已停止")?,
            _peer: self
                .peer
                .clone()
                .acquire_many_owned(n)
                .await
                .map_err(|_| "接收已停止")?,
            _global: self
                .global
                .clone()
                .acquire_many_owned(n)
                .await
                .map_err(|_| "接收已停止")?,
        })
    }
}

pub struct Queued {
    pub event: Event,
    pub _hold: Option<Hold>,
}
impl From<Event> for Queued {
    fn from(event: Event) -> Self {
        Self { event, _hold: None }
    }
}

pub struct Outgoing {
    pub bytes: Vec<u8>,
    pub _hold: Hold,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_recipient_is_bounded_and_does_not_monopolize_the_hub() {
        let global = Arc::new(Semaphore::new(GLOBAL));
        let a = Quota::new(&global);
        let b = Quota::new(&global);
        let first = a.try_acquire(MAX_MESSAGE).unwrap();
        assert!(a.try_acquire(MAX_MESSAGE).is_none());
        assert_eq!(global.available_permits(), GLOBAL - MAX_MESSAGE);
        let second = b.try_acquire(MAX_MESSAGE).unwrap();
        assert_eq!(global.available_permits(), MAX_MESSAGE);
        drop((first, second));
        assert_eq!(global.available_permits(), GLOBAL);
        let pending: Vec<_> = (0..SLOTS).map(|_| a.try_acquire(0).unwrap()).collect();
        assert!(a.try_acquire(0).is_none());
        drop(pending);
        assert!(a.try_acquire(1).is_some());
    }
}
