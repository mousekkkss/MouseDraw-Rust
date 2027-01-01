//! Count the exact postcard representation without retaining even one
//! serialized page. Callers continue to decide which budget applies.
use super::{INVALID, Result};
use postcard::{Error, ser_flavors::Flavor};
use serde::Serialize;

struct Length(usize);

impl Length {
    #[inline]
    fn charge(&mut self, count: usize) -> postcard::Result<()> {
        self.0 = self.0.checked_add(count).ok_or(Error::SerializeBufferFull)?;
        Ok(())
    }
}

impl Flavor for Length {
    type Output = usize;

    #[inline]
    fn try_push(&mut self, _: u8) -> postcard::Result<()> {
        self.charge(1)
    }

    #[inline]
    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.charge(bytes.len())
    }

    fn finalize(self) -> postcard::Result<usize> {
        Ok(self.0)
    }
}

pub(super) fn measure<T: Serialize>(value: &T) -> Result<usize> {
    postcard::serialize_with_flavor(value, Length(0)).map_err(|_| INVALID.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_length_matches_varints_sequences_and_binary_blocks() {
        for n in [0usize, 1, 126, 127, 128, 129, 255, 16_383, 16_384, 65_536] {
            let data = vec![255; n];
            let value = (n, "次", -132i16, &data, serde_bytes::Bytes::new(&data));
            assert_eq!(measure(&value).unwrap(), postcard::to_allocvec(&value).unwrap().len());
        }
    }

    #[test]
    fn wrapped_or_unserializable_lengths_are_never_accepted() {
        let mut len = Length(usize::MAX - 1);
        assert!(len.try_extend(&[1, 2]).is_err());
        assert_eq!(len.0, usize::MAX - 1);
        len.try_push(1).unwrap();
        assert!(len.try_push(1).is_err());
        struct Invalid;
        impl Serialize for Invalid {
            fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("invalid"))
            }
        }
        assert_eq!(measure(&Invalid).unwrap_err(), INVALID);
    }
}
