use super::*;
use unicode_segmentation::UnicodeSegmentation;

macro_rules! choices{
    ($name:ident,$first:ident $(,$option:ident)*)=>{
        #[derive(Default,Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        #[serde(rename_all="camelCase")]
        pub enum $name{#[default]$first,$($option),*}
    }
}
choices!(Baseline,Normal,Super,Sub);
choices!(Caps,None,All,Small);
choices!(Align,Left,Start,Right,End,Center);
choices!(Justify,None,ExceptLast,All);
choices!(VerticalAlign,Top,Center,Bottom);
choices!(Flow,Rtl,Ltr);
choices!(Latin,Pair,Upright,Rotate);

macro_rules! style{
    ($name:ident,$patch:ident,{$($field:ident:$ty:ty=$value:expr),+$(,)?})=>{
        #[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
        #[serde(default,rename_all="camelCase")]
        pub struct $name{$(pub $field:$ty),+}
        impl Default for $name{
            fn default()->Self{Self{$($field:$value),+}}
        }
        #[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
        #[serde(default,rename_all="camelCase")]
        pub struct $patch{$(#[serde(skip_serializing_if="Option::is_none")]pub $field:Option<$ty>),+}
        impl $patch{
            pub fn between(a:&$name,b:&$name)->Self{
                Self{$($field:if a.$field!=b.$field{Some(b.$field.clone())}else{None}),+}
            }
            pub fn full(b:&$name)->Self{Self{$($field:Some(b.$field.clone())),+}}
            pub fn apply(&self,s:&mut $name){$(if let Some(v)=&self.$field{s.$field.clone_from(v);})+}
            pub fn merge(&mut self,new:&Self,clear:bool){
                $(if new.$field.is_some(){self.$field=if clear{None}else{new.$field.clone()};})+
            }
            pub fn empty(&self)->bool{true$(&&self.$field.is_none())+}
        }
    }
}
style!(Character,CharacterPatch,{
    font:String="sans-serif".into(),size:f32=32.,weight:bool=false,italic:bool=false,
    color:String="#17151b".into(),stroke:f32=0.,outline:String="#ffffff".into(),opacity:f32=1.,
    tracking:f32=0.,shift:f32=0.,baseline:Baseline=Baseline::Normal,underline:bool=false,strike:bool=false,
    caps:Caps=Caps::None,stretch_x:f32=1.,stretch_y:f32=1.,kerning:bool=true,no_break:bool=false,
});
style!(Paragraph,ParagraphPatch,{
    spacing:f32=1.25,align:Align=Align::Left,justify:Justify=Justify::None,first_indent:f32=0.,
    start_indent:f32=0.,end_indent:f32=0.,before:f32=0.,after:f32=0.,
});

pub fn rgb(hex:&str)->Option<[u8;3]>{
    if hex.len()!=7||!hex.starts_with('#')||!hex.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit){return None;}
    let c=u32::from_str_radix(&hex[1..],16).ok()?.to_be_bytes();
    Some([c[1],c[2],c[3]])
}
pub fn hex(rgb:[u8;3])->String{
    format!("#{:02x}{:02x}{:02x}",rgb[0],rgb[1],rgb[2])
}
impl Character{
    fn valid(&self)->bool{
        !self.font.is_empty()&&self.font.len()<=640&&!self.font.chars().any(|c|c.is_control()||"\\/:<>;{}\"".contains(c))
            &&rgb(&self.color).is_some()&&rgb(&self.outline).is_some()
            &&(1.0..=4096.).contains(&self.size)&&(0.0..=512.).contains(&self.stroke)
            &&(0.0..=1.).contains(&self.opacity)&&(-1000.0..=10000.).contains(&self.tracking)
            &&(-4096.0..=4096.).contains(&self.shift)
            &&(0.03..=16.).contains(&self.stretch_x)&&(0.03..=16.).contains(&self.stretch_y)
    }
}
impl Paragraph{
    fn valid(&self)->bool{
        (0.1..=10.).contains(&self.spacing)&&(-8192.0..=8192.).contains(&self.first_indent)
            &&[self.start_indent,self.end_indent,self.before,self.after].into_iter().all(|n|(0.0..=8192.).contains(&n))
    }
}

/// Offsets are UTF-16 code units to preserve ranges in MDS 1 documents.
/// UI adapters convert character cursors only at the boundary.
#[derive(Default,Debug,Clone,Copy,PartialEq,Eq)]
pub struct Range{pub start:u32,pub end:u32}
impl Range{
    pub fn new(a:u32,b:u32)->Self{Self{start:a.min(b),end:a.max(b)}}
    pub fn chars(self,s:&str)->[usize;2]{
        [self.start,self.end].map(|v|{
            let mut n=0;
            s.chars().take_while(|ch|{n+=ch.len_utf16() as u32;n<=v}).count()
        })
    }
    pub fn from_chars(s:&str,a:usize,b:usize)->Self{
        let unit=|n:usize|s.chars().take(n).map(|ch|ch.len_utf16() as u32).sum();
        Self::new(unit(a),unit(b))
    }
    pub fn slice(self,s:&str)->&str{
        let a=byte(s,self.start);let b=byte(s,self.end);
        &s[a.min(b)..b]
    }
    pub fn partial(self,s:&str)->bool{self.start<self.end&&(self.start!=0||self.end<units(s))}
    pub fn graphemes(self,text:&str)->Self{
        let mut a=0;let mut b=0;let mut used=0;
        for g in text.graphemes(true){
            let next=used+units(g);
            if next<=self.start{a=next;}
            if used<self.end{b=next;}
            used=next;
            if next>=self.end{break;}
        }
        if self.start==self.end{b=a;}
        Self::new(a,b)
    }
}
pub fn units(s:&str)->u32{s.encode_utf16().count() as u32}
fn byte(s:&str,n:u32)->usize{
    let mut p=0;
    for (index,c) in s.char_indices(){
        p+=c.len_utf16() as u32;
        if p>n{return index;}
    }
    s.len()
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Run<T>{pub start:u32,pub end:u32,pub style:T}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Ruby{pub start:u32,pub end:u32,pub text:String,pub size:f32}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Spec{
    pub x:f32,
    pub y:f32,
    pub value:String,
    #[serde(flatten)]pub character:Character,
    #[serde(flatten)]pub paragraph:Paragraph,
    pub runs:Vec<Run<CharacterPatch>>,
    pub paragraphs:Vec<Run<ParagraphPatch>>,
    pub ruby:Vec<Ruby>,
    pub matrix:[f32;4],
    pub vertical:bool,
    pub flow:Flow,
    pub latin:Latin,
    pub box_width:f32,
    pub box_height:f32,
    pub clip_box:bool,
    pub valign:VerticalAlign,
    pub warp:Warp,
    pub path:Option<TextPath>,
}
impl Default for Spec{
    fn default()->Self{
        Self{x:0.,y:0.,value:String::new(),character:Default::default(),paragraph:Default::default(),
            runs:vec![],paragraphs:vec![],ruby:vec![],matrix:[1.,0.,0.,1.],vertical:false,
            flow:Flow::Rtl,latin:Latin::Pair,box_width:0.,box_height:0.,clip_box:false,
            valign:VerticalAlign::Top,warp:Default::default(),path:None}
    }
}
fn lookup<T>(runs:&[Run<T>],pos:u32)->Option<&T>{
    let i=runs.partition_point(|r|r.end<=pos);
    runs.get(i).filter(|r|r.start<=pos).map(|r|&r.style)
}
fn legal<T>(items:&[Run<T>],length:u32)->bool{
    items.len()<=8192&&items.iter().all(|r|r.start<r.end&&r.end<=length)&&items.windows(2).all(|w|w[0].end<=w[1].start)
}
fn insert<T:PartialEq>(out:&mut Vec<Run<T>>,start:u32,end:u32,style:T){
    if start>=end{return;}
    if let Some(prev)=out.last_mut()&&prev.end==start&&prev.style==style{prev.end=end;return;}
    out.push(Run{start,end,style});
}
fn patch<T:PartialEq+Clone+Default>(runs:&mut Vec<Run<T>>,area:Option<Range>,change:impl Fn(&mut T,bool),empty:impl Fn(&T)->bool){
    let mut cuts:Vec<_>=runs.iter().flat_map(|r|[r.start,r.end]).collect();
    if let Some(a)=area{cuts.extend([a.start,a.end]);}
    cuts.sort_unstable();cuts.dedup();
    let mut result=Vec::with_capacity(runs.len()+2);
    for pair in cuts.windows(2){
        let (start,end)=(pair[0],pair[1]);
        let mut value=lookup(runs,start).cloned().unwrap_or_default();
        if area.is_none_or(|a|start>=a.start&&end<=a.end){change(&mut value,area.is_none());}
        if !empty(&value){insert(&mut result,start,end,value);}
    }
    *runs=result;
}
fn replace<T:Clone+PartialEq>(runs:&mut Vec<Run<T>>,old:Range,added:u32){
    let mut updated=Vec::with_capacity(runs.len()+1);
    let past=old.start+added;
    for r in runs.iter().filter(|r|r.start<old.start){
        insert(&mut updated,r.start,r.end.min(old.start),r.style.clone());
    }
    let style=if old.start<old.end{lookup(runs,old.start)}else{lookup(runs,old.start.saturating_sub(1))};
    if let Some(s)=style{insert(&mut updated,old.start,past,s.clone());}
    for r in runs.iter().filter(|r|r.end>old.end){
        insert(&mut updated,r.start.max(old.end)-old.end+past,r.end-old.end+past,r.style.clone());
    }
    *runs=updated;
}
impl Spec{
    pub fn at(pos:Point,width:u32,fg:[u8;3],bg:[u8;3])->Self{
        Self{x:pos.x,y:pos.y,character:Character{color:hex(fg),outline:hex(bg),size:(width as f32/22.).round().max(12.),..Default::default()},..Default::default()}
    }
    pub fn validate(&self)->Result<()>{
        let n=units(&self.value);
        let [a,b,c,d]=self.matrix;
        if n as usize>MAX_GLYPHS||self.value.contains('\0')||self.x.abs()>1e7||self.y.abs()>1e7
            ||![self.x,self.y].iter().all(|v|v.is_finite())
            ||self.matrix.iter().any(|v|!v.is_finite()||v.abs()>512.)||(a*d-b*c).abs()<1e-10
            ||![self.box_width,self.box_height].iter().all(|v|(0.0..=65536.).contains(v))
            ||!self.warp.valid()||self.path.as_ref().is_some_and(|p|!p.valid())
            ||!legal(&self.runs,n)||!legal(&self.paragraphs,n)||self.ruby.len()>1024
            ||!self.character.valid()||!self.paragraph.valid(){return Err(INVALID.into());}
        for run in &self.runs{let mut c=self.character.clone();run.style.apply(&mut c);if !c.valid(){return Err(INVALID.into());}}
        for run in &self.paragraphs{let mut p=self.paragraph.clone();run.style.apply(&mut p);if !p.valid(){return Err(INVALID.into());}}
        let mut end=0;
        for mark in &self.ruby{
            if mark.start<end||mark.end>n||mark.start>=mark.end||mark.text.trim().is_empty()||units(&mark.text)>128||
                !(0.15..=1.).contains(&mark.size)||mark.text.contains(['\0','\r','\n']){return Err(INVALID.into());}
            end=mark.end;
        }
        Ok(())
    }
    pub fn character_at(&self,i:u32)->Character{
        let mut c=self.character.clone();
        if let Some(p)=lookup(&self.runs,i){p.apply(&mut c);}
        c
    }
    pub fn paragraph_at(&self,i:u32)->Paragraph{
        let mut p=self.paragraph.clone();
        if let Some(s)=lookup(&self.paragraphs,i){s.apply(&mut p);}
        p
    }
    pub fn selected_character(&self,r:Range)->Character{
        if r.partial(&self.value){self.character_at(r.start)}else{self.character.clone()}
    }
    pub fn selected_paragraph(&self,r:Range)->Paragraph{
        if r.partial(&self.value){self.paragraph_at(r.start)}else{self.paragraph.clone()}
    }
    fn paragraphs_of(&self,r:Range)->Option<Range>{
        if !r.partial(&self.value){return None;}
        let from=byte(&self.value,r.start);
        let to=byte(&self.value,r.end.saturating_sub(1));
        let a=self.value[..from].rfind('\n').map_or(0,|i|units(&self.value[..=i]));
        let b=self.value[to..].find('\n').map_or_else(||units(&self.value),|i|units(&self.value[..=to+i]));
        Some(Range::new(a,b))
    }
    pub fn set_character(&mut self,r:Range,change:CharacterPatch){
        if change.empty(){return;}
        let area=r.partial(&self.value).then(||r.graphemes(&self.value));
        if area.is_none(){change.apply(&mut self.character);}
        patch(&mut self.runs,area,|v,clear|v.merge(&change,clear),CharacterPatch::empty)
    }
    pub fn set_paragraph(&mut self,r:Range,change:ParagraphPatch){
        if change.empty(){return;}
        let area=self.paragraphs_of(r);
        if area.is_none(){change.apply(&mut self.paragraph);}
        patch(&mut self.paragraphs,area,|v,clear|v.merge(&change,clear),ParagraphPatch::empty)
    }
    pub fn clear_format(&mut self,r:Range){
        let area=r.partial(&self.value).then(||r.graphemes(&self.value));
        let paras=self.paragraphs_of(r);
        patch(&mut self.runs,area,|v,_|*v=Default::default(),CharacterPatch::empty);
        patch(&mut self.paragraphs,paras,|v,_|*v=Default::default(),ParagraphPatch::empty);
    }
    pub fn set_ruby(&mut self,r:Range,text:&str,size:f32){
        let r=r.graphemes(&self.value);
        if r.start>=r.end||r.slice(&self.value).contains('\n')||r.slice(&self.value).trim().is_empty(){return;}
        self.ruby.retain(|m|m.end<=r.start||m.start>=r.end);
        if !text.trim().is_empty(){
            let text=text.trim().chars().filter(|c|!c.is_control()).scan(0,|n,c|{*n+=c.len_utf16();(*n<=128).then_some(c)}).collect::<String>();
            if !text.is_empty(){
                let i=self.ruby.partition_point(|m|m.start<r.start);
                self.ruby.insert(i,Ruby{start:r.start,end:r.end,text,size:size.clamp(0.15,1.)});
            }
        }
    }
    /// Reconcile a text widget's new value with the previous selection.
    /// Favor the real insertion point when identical letters repeat.
    pub fn replace(&mut self,new:String,previous:Range){
        if self.value==new{return;}
        let a=&self.value;
        let old=units(a);let total=units(&new);
        let same=a.chars().zip(new.chars()).take_while(|(a,b)|a==b).map(|(v,_)|v.len_utf16() as u32).sum::<u32>();
        let tail=a.chars().rev().zip(new.chars().rev()).take_while(|(a,b)|a==b).map(|(v,_)|v.len_utf16() as u32).sum::<u32>();
        let retained=old.saturating_sub(previous.end);
        let short=old.min(total);
        let (start,suffix)=if previous.start<previous.end&&same>=previous.start&&tail>=retained
            &&previous.start+retained<=short{
            (previous.start,retained)
        }else{
            let preferred=if total<old{previous.start.saturating_sub(old-total)}else{previous.start};
            let prefix=same.min(preferred.max(short.saturating_sub(tail)));
            (prefix,tail.min(short-prefix))
        };
        let cut=Range::new(start,old-suffix);
        let add=total-start-suffix;
        replace(&mut self.runs,cut,add);
        replace(&mut self.paragraphs,cut,add);
        self.ruby.retain_mut(|r|{
            if r.end<=cut.start{return true;}
            if r.start<cut.end{return false;}
            r.start=r.start-cut.end+cut.start+add;r.end=r.end-cut.end+cut.start+add;
            true
        });
        self.value=new;
    }
}
