//! Bound temporary copies of color options independently of other metadata.
//! The record may carry unknown extensions, including many small JSON nodes.
use super::*;
use std::io::{self,Write};

struct Buffer {
    data:Vec<u8>,
    limit:usize,
}
impl Write for Buffer {
    fn write(&mut self,part:&[u8])->io::Result<usize> {
        if part.len()>self.limit.saturating_sub(self.data.len()) {
            return Err(io::Error::other(BUDGET));
        }
        self.data.extend_from_slice(part);
        Ok(part.len())
    }
    fn flush(&mut self)->io::Result<()> {Ok(())}
}
pub(super) fn data(v:&Value,scratch:&mut Budget)->Result<Vec<u8>> {
    // Vec growth can round the allocation up. Keep headroom before
    // extending it, then charge the actual capacity once serialization ends.
    let mut buffer=Buffer{data:vec![],limit:(scratch.0/2).min(HEAD_LIMIT)};
    serde_json::to_writer(&mut buffer,v).map_err(|_|BUDGET)?;
    scratch.spend(buffer.data.capacity())?;
    Ok(buffer.data)
}

pub(super) fn normalized(v:&Value,scratch:&mut Budget)->Result<String> {
    let first=data(v,scratch)?;
    let raw=directory::parse_json(&first,scratch)?;
    Ok(checksum(&data(&raw,scratch)?))
}
