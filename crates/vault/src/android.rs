use super::{MAX_BLOB, Platform, Slot};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JValue},
};
use zeroize::Zeroizing;

/// This reference owns only the stateless platform provider. It retains no
/// Activity, document, render looper, JNI local reference or authentication data.
pub(super) struct Keystore {
    pub vm: JavaVM,
    pub bridge: GlobalRef,
}

impl Keystore {
    fn call<T>(&self, f: impl FnOnce(&mut JNIEnv<'_>) -> jni::errors::Result<Option<T>>) -> Result<T,()> {
        let mut env = self.vm.attach_current_thread().map_err(|_| ())?;
        let result = env.with_local_frame(12,f);
        if env.exception_check().unwrap_or(true) {
            // Never propagate platform stack traces or exception strings
            // to a workbench dialog or an unrelated later JNI call.
            let _ = env.exception_clear();
            return Err(());
        }
        result.map_err(|_| ())?.ok_or(())
    }

    fn transform(&self, slot:Slot, name:&str, bytes:&[u8]) -> Result<Zeroizing<Vec<u8>>,()> {
        self.call(|env| {
            let input = env.byte_array_from_slice(bytes)?;
            // The Java provider clears its temporary input in finally.
            let value = env.call_method(
                self.bridge.as_obj(), name, "(I[B)[B",
                &[JValue::Int(i32::from(slot.id())),JValue::Object(input.as_ref())],
            )?.l()?;
            if value.is_null() {return Ok(None);}
            let output = JByteArray::from(value);
            let len = env.get_array_length(&output)? as usize;
            if !(1..=MAX_BLOB).contains(&len) {return Ok(None);}
            let copied = env.convert_byte_array(&output).map(Zeroizing::new);
            env.set_byte_array_region(&output,0,&vec![0;len])?;
            copied.map(Some)
        })
    }
}

impl Platform for Keystore {
    fn seal(&self,slot:Slot,data:&[u8]) -> Result<Vec<u8>,()> {
        let mut output = self.transform(slot,"seal",data)?;
        Ok(std::mem::take(&mut *output))
    }

    fn unseal(&self,slot:Slot,blob:&[u8]) -> Result<Zeroizing<Vec<u8>>,()> {
        self.transform(slot,"unseal",blob)
    }

    fn forget(&self,slot:Slot) -> Result<(),()> {
        self.call(|env| {
            let removed = env.call_method(
                self.bridge.as_obj(),"forget","(I)Z",&[JValue::Int(i32::from(slot.id()))],
            )?.z()?;
            Ok(removed.then_some(()))
        })
    }
}
