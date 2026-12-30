//! Ordinary displaced layers use standard PNG offsets. Distant, masked or
//! editable layers retain sparse spans in a checked, image-bound extension.
use super::*;
use strips::Span;
const NOTICE:&str="部分画布外像素或蒙版按 MouseDraw 扩展保存，其他 OpenRaster 编辑器可能只显示画布内内容";
const FALLBACK:&str="部分图层效果只能写出当前可见外观，其画布外数据请保留在 MDS 原稿中";
const CORRUPT:&str="画布外图层数据无效，未完成 OpenRaster 导出";

pub(in crate::ora) struct Surface<'a>{
    bytes:&'a [u8],
    checksum:String,
    rows:Vec<Span<'a>>,
    pub at:[i32;2],
    pub size:Coord,
    wide:bool,
}

impl<'a> Surface<'a>{
    fn inspect(bytes:&'a [u8],checksum:String,size:Coord,center:bool,room:&mut usize,ctx:&Context)->Result<Self>{
        let [mut left,mut top,mut right,mut bottom]=if center{[0,0,size[0]as i32,size[1]as i32]}
            else{[i32::MAX,i32::MAX,i32::MIN,i32::MIN]};
        let mut rows=Vec::new();
        let mut wide=false;
        strips::visit(bytes,size,|part|{
            if rows.len()%512==0{ctx.checkpoint()?;}
            *room=room.checked_sub(64).ok_or(LIMIT)?;
            if rows.len()>=1<<20{return Err(LIMIT.into());}
            left=left.min(part.x);right=right.max(part.x+part.width()as i32);
            top=top.min(part.y);bottom=bottom.max(part.y+1);
            if !wide{wide=part.bytes.chunks_exact(2).any(|v|v[0]!=v[1]);}
            rows.push(part);
            Ok(())
        })?;
        if rows.is_empty(){return Err(CORRUPT.into());}
        rows.sort_unstable_by_key(|s|(s.y,s.x));
        if rows.windows(2).any(|pair|pair[0].y==pair[1].y&&pair[0].x+pair[0].width()as i32>pair[1].x){
            return Err(CORRUPT.into());
        }
        ctx.checkpoint()?;
        Ok(Self{bytes,checksum,rows,at:[left,top],size:[(right-left)as u32,(bottom-top)as u32],wide})
    }

    fn load(d:&'a Document,l:&Layer,role:&str,room:&mut usize,ctx:&Context)->Result<Option<Self>>{
        let Some(raw)=l.metadata.get(&format!("{EDGE_PREFIX}{role}"))else{return Ok(None);};
        if raw.len()!=66{return Err(CORRUPT.into());}
        let digest:String=serde_json::from_str(raw).map_err(|_|CORRUPT)?;
        let bytes=d.assets.get(&format!("{EDGE_PREFIX}{digest}")).ok_or(CORRUPT)?;
        if bytes.len()>strips::MAX||hash(bytes,ctx)?!=digest{return Err(CORRUPT.into());}
        Self::inspect(bytes,digest,d.dimensions(),!l.pixels.is_empty(),room,ctx).map(Some)
    }

    fn affordable(&self,d:&Document,room:usize)->bool{
        let [w,h]=self.size;
        let area=u64::from(w)*u64::from(h);
        let page=u64::from(d.width)*u64::from(d.height);
        !(self.wide&&d.depth==Depth::Eight)&&safe_size(self.size).is_ok()
            &&w.saturating_sub(d.width)as usize<=room/24
            &&area<=page*4+(1<<20)
            &&area.saturating_sub(page)<=room as u64/16
    }

    pub(in crate::ora) fn fill(&self,d:&Document,l:&Layer,row:u32,line:&mut [Color])->Result<()>{
        line.fill([0;4]);
        let y=self.at[1]+row as i32;
        if y>=0&&y<d.height as i32{
            let mut x=self.at[0].max(0)as u32;
            let stop=(self.at[0]+self.size[0]as i32).max(0)as u32;
            let end=d.width.min(stop);
            while x<end{
                let data=l.pixels.row(x,y as u32,end);
                let pos=(x as i32-self.at[0])as usize;
                line[pos..pos+data.len()].copy_from_slice(data);
                x+=data.len()as u32;
            }
        }
        let first=self.rows.partition_point(|part|part.y<y);
        for part in self.rows[first..].iter().take_while(|part|part.y==y){
            let pos=(part.x-self.at[0])as usize;
            for i in 0..part.width(){line[pos+i]=part.color(i).ok_or(CORRUPT)?;}
        }
        Ok(())
    }
}

pub(in crate::ora) struct Plan<'a>{
    pixels:Option<Surface<'a>>,
    mask:Option<Surface<'a>>,
    pub free:usize,
}
impl<'a> Plan<'a>{
    pub(in crate::ora) fn read(d:&'a Document,l:&Layer,mut free:usize,ctx:&Context)->Result<Self>{
        let pixels=if l.group{None}else{Surface::load(d,l,"pixels",&mut free,ctx)?};
        let mask=if l.mask.is_none(){None}else{Surface::load(d,l,"mask",&mut free,ctx)?};
        Ok(Self{pixels,mask,free})
    }
    pub(in crate::ora) fn plain(&self,d:&Document)->Option<&Surface<'a>>{
        self.pixels.as_ref().filter(|p|self.mask.is_none()&&p.affordable(d,self.free))
    }
    pub(in crate::ora) fn present(&self)->bool{self.pixels.is_some()||self.mask.is_some()}
    pub(in crate::ora) fn write<W:Write+Seek>(&self,zip:&mut ZipWriter<W>,l:&Layer,
        text:&mut String,proof:Option<Proof<'_>>,ctx:&Context,notes:&mut Vec<String>)->Result<()>{
        if !self.present(){return Ok(());}
        let Some(proof)=proof else{note(notes,FALLBACK);return Ok(());};
        for (role,entry) in [("pixels",self.pixels.as_ref()),("mask",self.mask.as_ref())]{
            let Some(data)=entry else{continue;};
            let key=format!("data/{}-outer-{role}.mce",l.id);
            let bound=proof.binding(role,&data.checksum);
            start(zip,&key)?;
            for block in data.bytes.chunks(256<<10){
                ctx.checkpoint()?;
                zip.write_all(block).map_err(err)?;
            }
            text.push_str(&format!(r#" md:outer-{role}="{key}" md:outer-{role}-hash="{bound}""#));
        }
        note(notes,NOTICE);
        Ok(())
    }
}

pub(in crate::ora) struct Proof<'a>{
    pub visible:&'a str,pub source:&'a str,pub mask:&'a str,pub default:u16,
}
impl Proof<'_>{
    fn binding(&self,role:&str,checksum:&str)->String{
        digest(format!("ORA-MCE1\0{role}\0{checksum}\0{}\0{}\0{}\0{}",
            self.visible,self.source,self.mask,self.default).as_bytes())
    }
}
impl<R:Read+Seek> Reader<'_,R>{
    pub(in crate::ora) fn outer(&mut self,n:Node<'_,'_>,l:&mut Layer,at:[i32;2])->Result<()>{
        let expected=|key:&str|n.attribute((NS,key))
            .filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or(BAD_EXT);
        for (role,field,check) in [("pixels","outer-pixels","outer-pixels-hash"),("mask","outer-mask","outer-mask-hash")]{
            let Some(path)=n.attribute((NS,field))else{
                if n.attribute((NS,check)).is_some(){return Err(BAD_EXT.into());}
                continue;
            };
            if at!=[0,0]||role=="pixels"&&l.group||role=="mask"&&l.mask.is_none()
                ||!path.starts_with("data/")||!path.ends_with(".mce"){return Err(BAD_EXT.into());}
            let visible=if l.group{""}else{expected("visible-hash")?};
            let source=if n.attribute((NS,"source")).is_some(){expected("source-hash")?}else{visible};
            let mask=if l.mask.is_some(){expected("mask-hash")?}else{""};
            let proof=Proof{visible,source,mask,default:if l.mask.is_some(){l.mask_default}else{0}};
            let data=bytes(&mut self.zip,path,(self.free/3).min(strips::MAX),self.ctx)?;
            self.total=self.total.checked_sub(data.len()as u64).ok_or(LIMIT)?;
            let checksum=hash(&data,self.ctx)?;
            if expected(check)?!=proof.binding(role,&checksum){return Err(BAD_EXT.into());}
            let mut room=self.free.checked_sub(data.capacity()).ok_or(LIMIT)?;
            drop(Surface::inspect(&data,checksum.clone(),self.doc.dimensions(),false,&mut room,self.ctx)?);
            self.stage(l,role,data,checksum)?;
        }
        Ok(())
    }
}
