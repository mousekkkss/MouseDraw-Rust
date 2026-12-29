use super::*;
const BASE:u32=65536;
const ENTRY:usize=88;

pub(super) struct Memory{available:usize,histogram_words:usize}
impl Memory{
    pub(super) fn new(n:usize)->Self{Self{available:n,histogram_words:0}}
    pub(super) fn take(&mut self,bytes:usize)->Result<()>{
        self.available=self.available.checked_sub(bytes).ok_or(MEMORY)?;Ok(())
    }
    pub(super) fn release(&mut self,bytes:usize){self.available=self.available.saturating_add(bytes);}
    fn pair(&mut self)->Result<()>{
        self.histogram_words+=2;
        if self.histogram_words>500_000{return Err("直方图过多，请减少分区或关闭直方图".into());}
        self.take(32)
    }
}
#[derive(Default)]
pub(super) struct Counts{
    map:BTreeMap<u32,u64>,sum:u64,
}
impl Counts{
    pub(super) fn bytes(&self)->usize{self.map.len()*ENTRY}
    fn bump(&mut self,key:u32,n:u64,mem:&mut Memory)->Result<()>{
        match self.map.entry(key){
            Entry::Occupied(mut v)=>*v.get_mut()+=n,
            Entry::Vacant(v)=>{mem.take(ENTRY)?;v.insert(n);}
        }
        Ok(())
    }
    pub(super) fn merge(&mut self,mut from:Self,mem:&mut Memory){
        if from.map.len()>self.map.len(){std::mem::swap(self,&mut from);}
        self.sum+=from.sum;
        for (key,n) in from.map{
            match self.map.entry(key){
                Entry::Occupied(mut v)=>{*v.get_mut()+=n;mem.release(ENTRY);}
                Entry::Vacant(v)=>{v.insert(n);}
            }
        }
    }
    fn color(&mut self,px:Color,n:u64,c:&mut Collector<'_>)->Result<()>{
        let [r,g,b,_]=px.map(u32::from);
        let light=(299*r+587*g+114*b+500)/1000;
        let y=if c.depth==8{(light+128)/257}else{light};
        self.sum+=u64::from(y)*n;
        self.bump(y,n,&mut c.memory)?;
        if c.options.histogram{
            let [r,g,b,a]=px;
            for (i,value) in [r,g,b,a,light as u16].into_iter().enumerate(){
                let key=BASE+i as u32*256+(value as u32+128)/257;
                self.bump(key,n,&mut c.memory)?;
            }
        }
        Ok(())
    }
    pub(super) fn observe(&mut self,d:&Document,y:u32,mut x:u32,end:u32,c:&mut Collector<'_>)->Result<()>{
        let mut row=[[0;4];tiles::SIDE];
        while x<end{
            if x.is_multiple_of(1024){c.ctx.checkpoint()?;}
            let n=tiles::span(x,end);
            let current=if c.options.merged{
                sample_span(d,x,y,false,&mut row[..n]);&row[..n]
            }else{d.active_layer().pixels.row(x,y,end)};
            let mut i=0;
            while i<n{
                let px=current[i];let mut j=i+1;
                while j<n&&current[j]==px{j+=1;}
                self.color(px,(j-i)as u64,c)?;i=j;
            }
            x+=n as u32;
        }
        Ok(())
    }
    pub(super) fn read(&self,n:u64,mem:&mut Memory)->Result<(Option<Gray>,Option<Arc<Histogram>>)>{
        if self.map.is_empty(){return Ok((None,None));}
        let mut passed=0;
        let mut lo=u16::MAX;let mut hi=0;let mut middle=0;
        for (&value,&count) in self.map.range(..BASE){
            for index in [(n-1)/2,n/2]{
                if index>=passed&&index<passed+count{middle+=value;}
            }
            passed+=count;
            lo=lo.min(value as u16);hi=value as u16;
        }
        let gray=Gray{mean:self.sum as f64/n as f64,median:middle as f64*0.5,min:lo,max:hi,sum:self.sum};
        let mut channels:Option<Histogram>=None;
        for (&key,&count) in self.map.range(BASE..){
            mem.pair()?;
            channels.get_or_insert_with(Default::default)[((key-BASE)/256)as usize].0.extend([u64::from(key%256),count]);
        }
        Ok((Some(gray),channels.map(Arc::new)))
    }
}
