//! One primitive return value per JNI frame, no allocation or extra
//! transition. The low bit acknowledges an actual submission. The high
//! bits are the next delay in milliseconds plus one, or zero for idle.
use std::time::Duration;

// Separate from all nonnegative submission and retry packets. The low
// bit remains clear until the retained frame actually submits.
pub(crate) const PENDING: i64 = -2;

pub(crate) fn reply(submitted:bool, delay:Option<Duration>)->i64{
    let wake=delay.map_or(0,|d|d.as_millis().min(i32::MAX as u128)as i64+1);
    (wake<<1)|i64::from(submitted)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn acquire_retry_is_distinct_from_idle_and_a_completed_frame(){
        assert_eq!(PENDING & 1, 0);
        assert_eq!(reply(false,None),0);
        assert_eq!(reply(true,None),1);
        assert_eq!(reply(true,Some(Duration::ZERO)),3);
        assert_eq!(reply(false,Some(Duration::from_millis(8))),18);
        assert_eq!(reply(true,Some(Duration::from_millis(8))),19);
        assert_eq!(reply(true,Some(Duration::MAX)),4_294_967_297);
    }
}
