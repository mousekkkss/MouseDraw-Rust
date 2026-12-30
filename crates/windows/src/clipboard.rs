//! Image-only exchange for explicit editing commands. Handles never enter a
//! document or action. Encode on a worker, then publish prebuilt data only if
//! the UI still has the same target and no other client copied since the click.
use mousedraw_studio::{ImageClipboard, ImageFormat, PreparedImage};
use windows_sys::Win32::{
    Foundation::{GlobalFree,HGLOBAL,HWND},
    System::{
        DataExchange::{CloseClipboard,EmptyClipboard,GetClipboardData,GetClipboardSequenceNumber,
            IsClipboardFormatAvailable,OpenClipboard,RegisterClipboardFormatW,SetClipboardData},
        Memory::{GMEM_MOVEABLE,GMEM_ZEROINIT,GlobalAlloc,GlobalLock,GlobalSize,GlobalUnlock},
    },
    UI::WindowsAndMessaging::IsWindow,
};

const CF_DIB:u32=8;
const CF_DIBV5:u32=17;
const BUSY:&str="系统剪贴板正忙，请稍后重试";
const STALE:&str="系统剪贴板已变化，请重新操作";
const EMPTY:&str="剪贴板中没有可用图像";
const LARGE:&str="系统图片超出内存预算，请另存后置入";

pub struct Images { owner:isize, png:u32 }
impl Images {
    pub fn new(owner:isize) -> Self {
        let name = [b'P' as u16,b'N' as u16,b'G' as u16,0];
        // SAFETY: name is a terminated UTF-16 string, retained for the call.
        let png = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        Self {owner,png}
    }
    fn code(&self, format:ImageFormat) -> u32 {
        match format {
            ImageFormat::Png=>self.png,
            ImageFormat::DibV5=>CF_DIBV5,
            ImageFormat::Dib=>CF_DIB,
        }
    }
}

fn sequence() -> u32 {
    // SAFETY: no memory is provided and this never retrieves clipboard data.
    unsafe { GetClipboardSequenceNumber() }
}

struct Open;
impl Open {
    fn acquire(owner:isize, prior:u32) -> Result<Self,String> {
        // SAFETY: the owning winit window is not dereferenced here. A stale
        // window or a busy clipboard fails without changing its contents.
        unsafe {
            if IsWindow(owner as HWND)==0 || OpenClipboard(owner as HWND)==0 {
                return Err(BUSY.into());
            }
        }
        let guard=Self;
        if sequence()!=prior { return Err(STALE.into()); }
        Ok(guard)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: only constructed after OpenClipboard on this same thread.
        unsafe { CloseClipboard(); }
    }
}

/// An unlocked, owned movable block. It can be transferred across threads.
/// No pointer from GlobalLock survives either private copy operation.
struct Block(usize);
impl Block {
    fn from_bytes(bytes:&[u8]) -> Result<Self,String> {
        if bytes.is_empty() { return Err(EMPTY.into()); }
        // SAFETY: the allocation has room for bytes.len() initialized bytes.
        // Zero-fill also clears padding from the Windows allocator.
        unsafe {
            let raw=GlobalAlloc(GMEM_MOVEABLE|GMEM_ZEROINIT,bytes.len());
            if raw.is_null() { return Err(LARGE.into()); }
            let owned=Self(raw as usize);
            let p=GlobalLock(raw);
            if p.is_null() { return Err(LARGE.into()); }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(),p.cast::<u8>(),bytes.len());
            GlobalUnlock(raw);
            Ok(owned)
        }
    }
    fn publish(self, format:u32, _: &Open) -> bool {
        // SAFETY: prepared moveable memory is unlocked. Only a successful
        // SetClipboardData transfers ownership to Windows.
        if unsafe {SetClipboardData(format,self.0 as HGLOBAL)}.is_null() { return false; }
        std::mem::forget(self);
        true
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: owned for the whole lifetime unless publish transferred it.
        unsafe { GlobalFree(self.0 as HGLOBAL); }
    }
}

fn read_bytes(id:u32,limit:usize,_:&Open) -> Result<Vec<u8>,String> {
    // SAFETY: only PNG, CF_DIBV5 and CF_DIB are accepted. A clipboard
    // owner retains the source HGLOBAL. Bound the allocation, copy the
    // bytes while locked and leave decoding to the caller after close.
    unsafe {
        let handle=GetClipboardData(id);
        if handle.is_null() { return Err(EMPTY.into()); }
        let n=GlobalSize(handle);
        if n==0 { return Err(EMPTY.into()); }
        if n>limit || n>isize::MAX as usize { return Err(LARGE.into()); }
        let mut data=Vec::new();
        data.try_reserve_exact(n).map_err(|_| LARGE)?;
        let p=GlobalLock(handle);
        if p.is_null() { return Err(EMPTY.into()); }
        std::ptr::copy_nonoverlapping(p.cast::<u8>(),data.as_mut_ptr(),n);
        data.set_len(n);
        GlobalUnlock(handle);
        Ok(data)
    }
}

impl ImageClipboard for Images {
    fn sequence(&self)->u32 {sequence()}

    fn read(&self,stamp:u32,limit:usize) -> Result<(ImageFormat,Vec<u8>),String> {
        let open=Open::acquire(self.owner,stamp)?;
        for kind in [ImageFormat::Png,ImageFormat::DibV5,ImageFormat::Dib] {
            let id=self.code(kind);
            // SAFETY: these are system or registered format identifiers.
            if id!=0 && unsafe {IsClipboardFormatAvailable(id)}!=0 {
                return Ok((kind,read_bytes(id,limit,&open)?));
            }
        }
        Err(EMPTY.into())
    }

    fn prepare(&self,stamp:u32,images:Vec<(ImageFormat,Vec<u8>)>) -> Result<PreparedImage,String> {
        let mut blocks=Vec::new();
        for (format,bytes) in images {
            let id=self.code(format);
            if id==0 {return Err("无法注册系统图片格式".into());}
            blocks.push((id,Block::from_bytes(&bytes)?));
        }
        if blocks.is_empty(){return Err(EMPTY.into());}
        let owner=self.owner;
        Ok(Box::new(move||{
            let open=Open::acquire(owner,stamp)?;
            // SAFETY: clipboard ownership was acquired using the live HWND.
            // Every allocation and target check precedes EmptyClipboard.
            if unsafe {EmptyClipboard()}==0 { return Err(BUSY.into()); }
            let mut copied=0;
            for (id,block) in blocks {
                if block.publish(id,&open){copied+=1;}
            }
            if copied==0 {return Err("无法写入系统剪贴板，请重新复制".into());}
            Ok(())
        }))
    }
}
