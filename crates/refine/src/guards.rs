use super::*;

pub(crate) const ROOT_LIMIT:usize=16<<20;
pub(crate) struct Work<'a>{
    pub ctx:&'a Context,
    pub left:usize,
    pub warnings:Vec<String>,
}
impl<'a> Work<'a>{
    pub fn new(budget:usize,ctx:&'a Context)->Result<Self>{
        ctx.checkpoint()?;
        Ok(Self{ctx,left:budget,warnings:vec![]})
    }
    pub fn warn(&mut self,note:&str){
        if !self.warnings.iter().any(|n|n==note){self.warnings.push(note.to_owned());}
    }
    pub fn claim(&mut self,n:usize)->Result<()>{
        self.ctx.checkpoint()?;
        self.left=self.left.checked_sub(n).ok_or(BUDGET)?;
        Ok(())
    }
    pub fn parse(&mut self,s:&str,limit:usize)->Result<Value>{
        self.parse_bounded(s,limit,96,750_000,false)
    }
    pub fn exchange(&mut self,raw:&[u8],limit:usize)->Result<Value>{
        if raw.len()>limit{return Err(BIG.into());}
        let utf8=std::str::from_utf8(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw))
            .map_err(|_|"精修配置需要 UTF-8 文本")?;
        let value=self.parse_bounded(utf8,limit,26,300_000,true)?;
        object(&value)?;
        Ok(value)
    }
    fn parse_bounded(&mut self,s:&str,limit:usize,max_depth:i32,max_nodes:usize,wire:bool)->Result<Value>{
        if s.len()>limit{return Err(BUDGET.into());}
        let (mut string,mut escape,mut nodes,mut depth)=(false,false,1usize,0i32);
        let (mut width,mut escaped,mut scratch)=(0usize,false,0usize);
        for chunk in s.as_bytes().chunks(128<<10){
            self.ctx.checkpoint()?;
            for &byte in chunk{
                if string{width+=1;}
                if escape{escape=false;continue;}
                if byte==b'"'{
                    if escaped{scratch=scratch.max(width);}
                    width=0;escaped=false;string=!string;continue;
                }
                if string{escape=byte==b'\\';escaped|=escape;continue;}
                match byte{
                    b'{'|b'['=>{depth+=1;nodes+=1;}
                    b'}'|b']'=>depth-=1,
                    b':'|b','=>nodes+=1,
                    _=>{}
                }
                if !(0..=max_depth).contains(&depth)||nodes>max_nodes{return Err(BUDGET.into());}
            }
        }
        if string||depth!=0{return Err(BAD.into());}
        if !wire{
            self.claim(s.len()*3+nodes*80)?;
            return serde_json::from_str(s).map_err(|_|BAD.into());
        }
        // Encoded pictures dominate the file. Unescaped JSON strings can
        // be read directly from the input into the owned value.
        self.claim(s.len()+nodes*128+scratch*2)?;
        let value=serde_json::from_str(s).map_err(|_|"精修 JSON 文件内容不完整")?;
        self.left+=scratch*2;
        Ok(value)
    }
}
pub(crate) fn object(v:&Value)->Result<()>{
    if v.is_object(){Ok(())}else{Err(BAD.into())}
}
pub(crate) fn valid_id(s:&str)->bool{
    !s.is_empty()&&s.len()<=96&&s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))&&
        !["__proto__","prototype","constructor","sk-","pst-","eyj"].iter().any(|p|s.to_ascii_lowercase().starts_with(p))
}
pub(crate) fn dimension([w,h]:[u32;2])->Result<[u32;2]>{
    if w==0||h==0||w>16384||h>16384||u64::from(w)*u64::from(h)>67_108_864{return Err(SIZE.into());}
    Ok([w,h])
}
pub(crate) fn bounds([x,y,w,h]:Area,[width,height]:[u32;2])->Result<Area>{
    if x<0||y<0||w<=0||h<=0||x as u64+w as u64>width as u64||y as u64+h as u64>height as u64{
        return Err(SIZE.into());
    }
    Ok([x,y,w,h])
}
fn risky_key(s:&str)->bool{
    let key:String=s.chars().filter(char::is_ascii_alphanumeric).map(|c|c.to_ascii_lowercase()).collect();
    matches!(key.as_str(),"proto"|"prototype"|"constructor"|"key"|"auth"|"login"|"url"|"uri"|"host"|"address"|
        "server"|"session"|"headers"|"path"|"filename"|"directory"|"folder"|"refkeys"|"modelrepo"|"taggerspace"|
        "autoupload"|"autogenerate"|"autotagboxes"|"autoretry"|"webhook"|"bearer"|"signature")||
        ["apikey","secret","accesskey","token","password","passphrase","credential","authorization",
            "cookie","endpoint","authkey","sessionid","privatekey","servicekey","apiurl","baseurl","filepath",
            "localpath","downloadurl","uploadurl","sessionkey"].iter().any(|key_part|key.contains(key_part))
}
fn risky_text(s:&str)->bool{
    let lower=s.to_ascii_lowercase();
    if lower.trim_start().starts_with('/')||lower.contains("\\\\")||lower.as_bytes().windows(3).any(|v|
        v[0].is_ascii_alphabetic()&&v[1]==b':'&&matches!(v[2],b'\\'|b'/')){return true;}
    if ["://","file:","javascript:","mailto:","blob:","data:","www.","bearer ","authorization:",
        "private key-----","basic y","/users/","/home/","/storage/","/data/user/"].iter().any(|m|lower.contains(m)){
        return true;
    }
    for part in lower.split(|c:char|!c.is_ascii_alphanumeric()&&!matches!(c,'-'|'_'|'.')){
        if part.len()>=15&&["sk-","pst-","ghp_","github_pat_","xoxb-","xoxp-","akia","eyj"].iter().any(|p|part.starts_with(p)){return true;}
    }
    if lower.contains(['=',':']){
        let compact:String=lower.chars().filter(|c|!c.is_ascii_whitespace()&&!matches!(c,'_'|'-'|'"'|'\'')).collect();
        if ["apikey","token","password","authorization","cookie","clientsecret","accesskey","secretkey"].iter().any(|k|
            compact.contains(&format!("{k}="))||compact.contains(&format!("{k}:"))){return true;}
    }
    false
}
fn sanitize(v:&mut Value,depth:usize,count:&mut usize,removed:&mut bool)->Result<()>{
    *count+=1;
    if depth>26||*count>300_000{return Err(BIG.into());}
    match v{
        Value::Object(map)=>{
            map.retain(|k,_|{
                let block=k.len()>256||risky_key(k)||risky_text(k)||k.chars().any(char::is_control);
                *removed|=block;!block
            });
            for child in map.values_mut(){sanitize(child,depth+1,count,removed)?;}
        }
        Value::Array(rows)=>{for item in rows{sanitize(item,depth+1,count,removed)?;}}
        Value::String(s)=>{
            if s.len()>256<<10{return Err(BIG.into());}
            if risky_text(s){s.clear();*removed=true;}
            else{
                let len=s.len();
                s.retain(|c|!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')&&
                    (!c.is_control()||matches!(c,'\n'|'\r'|'\t')));
                *removed|=len!=s.len();
            }
        }
        _=>{}
    }
    Ok(())
}
/// Apply only to the two refinement subtrees, never to links in a slice,
/// reference-board titles, unrelated application settings or other tools.
pub(crate) fn clean(v:&mut Value,work:&mut Work<'_>)->Result<()>{
    let mut removed=false;
    let mut count=0;
    sanitize(v,0,&mut count,&mut removed)?;
    if removed{work.warn(PRIVATE);}
    Ok(())
}
