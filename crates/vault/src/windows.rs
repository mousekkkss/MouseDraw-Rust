use super::{MAX_BLOB, Platform, Slot};
use std::{ptr, slice};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::{Zeroize, Zeroizing};

pub(super) struct Dpapi;

fn input(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB,()> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| ())?,
        // Historical C ABI uses a mutable member even for input-only blobs.
        pbData: bytes.as_ptr().cast_mut(),
    })
}

struct Allocation(CRYPT_INTEGER_BLOB);

impl Allocation {
    fn data(&self) -> &[u8] {
        // SAFETY: constructed only for a successful DPAPI allocation with
        // a checked length. The allocation remains owned for this borrow.
        unsafe { slice::from_raw_parts(self.0.pbData,self.0.cbData as usize) }
    }
}

impl Drop for Allocation {
    fn drop(&mut self) {
        // SAFETY: the successful call handed us a unique LocalAlloc block.
        // Erase cleartext before freeing it, including early returns.
        unsafe {
            let len = self.0.cbData as usize;
            if len > 0 && len <= isize::MAX as usize {
                slice::from_raw_parts_mut(self.0.pbData,len).zeroize();
            }
            LocalFree(self.0.pbData.cast());
        }
    }
}

fn apply(slot: Slot, data: &[u8], protect: bool) -> Result<Allocation,()> {
    let source = input(data)?;
    // Public domain separation only. Account protection is supplied by DPAPI.
    let purpose = input(slot.purpose())?;
    let mut result = CRYPT_INTEGER_BLOB {cbData:0, pbData:ptr::null_mut()};
    // SAFETY: both input byte slices are valid throughout the synchronous
    // call. No UI prompt, machine-wide grant or output description is used.
    let ok = unsafe {
        if protect {
            CryptProtectData(&source,ptr::null(),&purpose,ptr::null(),ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,&mut result)
        } else {
            CryptUnprotectData(&source,ptr::null_mut(),&purpose,ptr::null(),ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,&mut result)
        }
    };
    if ok == 0 || result.pbData.is_null() {return Err(());}
    let output = Allocation(result);
    if !(1..=MAX_BLOB).contains(&(output.0.cbData as usize)) {return Err(());}
    Ok(output)
}

impl Platform for Dpapi {
    fn seal(&self,slot:Slot,data:&[u8]) -> Result<Vec<u8>,()> {
        Ok(apply(slot,data,true)?.data().to_vec())
    }

    fn unseal(&self,slot:Slot,blob:&[u8]) -> Result<Zeroizing<Vec<u8>>,()> {
        Ok(Zeroizing::new(apply(slot,blob,false)?.data().to_vec()))
    }

    fn forget(&self, _:Slot) -> Result<(),()> {
        // The system owns the current account's DPAPI master keys.
        Ok(())
    }
}
