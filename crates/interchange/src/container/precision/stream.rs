//! One bounded decoder per active image plane. The underlying file is
//! shared by seeking only on refills. A single-strip source does not need a
//! second canvas-sized sample buffer.
use super::*;
use flate2::{Decompress,FlushDecompress,Status};
use std::io::BufRead;

struct Range<'a,R>{
    file:&'a RefCell<R>,
    at:u64,
    left:u64,
    ctx:&'a Context,
}
impl<R:Read+Seek> Read for Range<'_,R>{
    fn read(&mut self,buf:&mut [u8])->io::Result<usize>{
        if self.left==0||buf.is_empty(){return Ok(0);}
        self.ctx.checkpoint().map_err(io::Error::other)?;
        let mut f=self.file.borrow_mut();
        f.seek(SeekFrom::Start(self.at))?;
        let request=self.left.min(buf.len() as u64)as usize;
        let n=f.read(&mut buf[..request])?;
        self.left-=n as u64;
        self.at+=n as u64;
        Ok(n)
    }
}

fn one(r:&mut impl Read)->Result<u8>{
    let mut byte=[0];
    r.read_exact(&mut byte).map_err(|_|TIFF)?;
    Ok(byte[0])
}

// TIFF uses MSB-first codes and changes width one entry earlier than GIF.
// Store prefix links rather than growing an unbounded vector of strings.
struct Lzw{
    codes:Vec<(u16,u8)>,
    stack:Vec<u8>,
    bits:usize,
    available:usize,
    input:u32,
    previous:Option<u16>,
    first:u8,
    done:bool,
}
impl Lzw{
    fn new()->Self{
        let mut codes=Vec::with_capacity(4096);
        codes.resize(258,(0,0));
        Self{codes,stack:Vec::with_capacity(4096),bits:9,available:0,input:0,previous:None,first:0,done:false}
    }
    fn next(&mut self,r:&mut impl Read)->Result<Option<u8>>{
        while self.stack.is_empty(){
            if self.done{return Ok(None);}
            while self.available<self.bits{
                self.input=(self.input<<8)|u32::from(one(r)?);
                self.available+=8;
            }
            self.available-=self.bits;
            let code=((self.input>>self.available)&((1<<self.bits)-1)) as u16;
            if code==256{
                self.codes.truncate(258);
                self.bits=9;
                self.previous=None;
                continue;
            }
            if code==257{self.done=true;return Ok(None);}
            let mut link=code;
            if usize::from(code)==self.codes.len(){
                link=self.previous.ok_or(TIFF)?;
                self.stack.push(self.first);
            }
            while link>=258{
                if self.stack.len()>=4095{return Err(TIFF.into());}
                let &(prefix,suffix)=self.codes.get(usize::from(link)).ok_or(TIFF)?;
                if prefix>=link{return Err(TIFF.into());}
                self.stack.push(suffix);
                link=prefix;
            }
            if link>255{return Err(TIFF.into());}
            self.first=link as u8;
            self.stack.push(self.first);
            if let Some(previous)=self.previous&&self.codes.len()<4096{
                self.codes.push((previous,self.first));
                if self.bits<12&&self.codes.len()==(1usize<<self.bits)-1{self.bits+=1;}
            }
            self.previous=Some(code);
        }
        Ok(self.stack.pop())
    }
}
enum State{
    Plain,
    Run{pending:usize,repeated:Option<u8>},
    Lzw(Lzw),
    Deflate{stream:Box<Decompress>,done:bool},
}

pub(super) struct Reader<'a,R>{
    source:BufReader<Range<'a,R>>,
    state:State,
}
impl<'a,R:Read+Seek> Reader<'a,R>{
    pub fn new(file:&'a RefCell<R>,plan:&Plan,chunk:usize,ctx:&'a Context)->Result<Self>{
        let state=match plan.compression{
            1=>State::Plain,
            5=>State::Lzw(Lzw::new()),
            8|32946=>State::Deflate{stream:Box::new(Decompress::new(true)),done:false},
            32773=>State::Run{pending:0,repeated:None},
            _=>return Err(UNSUPPORTED.into()),
        };
        let range=Range{file,at:u64::from(plan.offsets[chunk]),left:u64::from(plan.lengths[chunk]),ctx};
        Ok(Self{source:BufReader::with_capacity(16384,range),state})
    }

    fn deflate(
        input:&mut impl BufRead,z:&mut Decompress,done:&mut bool,output:&mut [u8],
    )->Result<usize>{
        let mut n=0;
        while !*done&&n<output.len(){
            let buf=input.fill_buf().map_err(err)?;
            let before=[z.total_in(),z.total_out()];
            let status=z.decompress(buf,&mut output[n..],FlushDecompress::None).map_err(|_|TIFF)?;
            let used=(z.total_in()-before[0])as usize;
            let produced=(z.total_out()-before[1])as usize;
            *done=status==Status::StreamEnd;
            if !*done&&used==0&&produced==0{return Err(TIFF.into());}
            input.consume(used);
            n+=produced;
        }
        Ok(n)
    }
    pub fn row(&mut self,output:&mut [u8])->Result<()>{
        let r=&mut self.source;
        match &mut self.state{
            State::Plain=>r.read_exact(output).map_err(err)?,
            State::Lzw(lzw)=>{
                for b in output{*b=lzw.next(r)?.ok_or(TIFF)?;}
            }
            State::Deflate{stream,done}=>{
                if Self::deflate(r,stream,done,output)?!=output.len(){return Err(TIFF.into());}
            }
            State::Run{pending,repeated}=>{
                let mut p=0;
                while p<output.len(){
                    if *pending==0{
                        let command=one(r)?;
                        if command==128{continue;}
                        if command<128{
                            *pending=usize::from(command)+1;
                            *repeated=None;
                        }else{
                            *pending=257-usize::from(command);
                            *repeated=Some(one(r)?);
                        }
                    }
                    let n=(*pending).min(output.len()-p);
                    if let Some(b)=*repeated{output[p..p+n].fill(b);}
                    else{r.read_exact(&mut output[p..p+n]).map_err(err)?;}
                    p+=n;
                    *pending-=n;
                }
            }
        }
        Ok(())
    }
    pub fn finish(mut self)->Result<()>{
        let r=&mut self.source;
        let valid=match &mut self.state{
            State::Plain=>true,
            State::Run{pending,..}=>*pending==0,
            State::Lzw(lzw)=>lzw.next(r)?.is_none(),
            State::Deflate{stream,done}=>Self::deflate(r,stream,done,&mut [0])?==0&&*done,
        };
        if !valid{return Err(TIFF.into());}
        Ok(())
    }
}
