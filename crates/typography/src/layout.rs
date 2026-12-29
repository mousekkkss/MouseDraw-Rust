//! Shape script runs before wrapping. Cluster order stays logical until the
//! final line boundaries are known. One glyph may represent several letters.
use super::*;
use fonts::Book;
use rustybuzz::{Feature,Direction,UnicodeBuffer};
use std::{sync::Arc,collections::BTreeMap};
use unicode_segmentation::UnicodeSegmentation;
use unicode_bidi::{BidiInfo,Level};
use unicode_script::{Script,UnicodeScript};

#[derive(Clone,Copy,PartialEq,Eq)]
enum Mode{Plain,Sideways,Pair}
struct Part{
    face:usize,style:Arc<Character>,ruby:Option<usize>,
    mode:Mode,level:Level,script:Script,size:f32,
    token:String,
}
impl Part{
    fn compatible(&self,b:&Self)->bool{
        self.face==b.face&&self.ruby==b.ruby&&self.mode==b.mode&&self.mode!=Mode::Pair&&
            self.level==b.level&&self.script==b.script&&self.size==b.size&&Arc::ptr_eq(&self.style,&b.style)
    }
}
pub(crate) struct Letter{pub glyph:u16,pub x:f32,pub y:f32}
pub(crate) struct Cell{
    pub face:usize,pub style:Arc<Character>,pub glyphs:Vec<Letter>,
    pub sx:f32,pub sy:f32,pub size:f32,
    width:f32,height:f32,advance:f32,track:f32,
    mode:Mode,level:Level,ruby:Option<usize>,initial:char,
}
impl Cell{
    fn step(&self)->f32{(self.advance+self.track).max(0.001)}
    fn shift(&self)->f32{
        self.style.shift+self.style.size*match self.style.baseline{Baseline::Normal=>0.,Baseline::Super=>0.38,Baseline::Sub=>-0.22}
    }
}
pub(crate) struct Placed{
    pub cell:Cell,
    pub origin:Point,
    pub along:Point,
    pub down:Point,
    pub bars:Vec<[Point;4]>,
}
impl Placed{
    pub fn position(&self,x:f32,y:f32)->Point{self.origin+self.along*x+self.down*y}
}
pub(crate) struct Layout{
    pub cells:Vec<Placed>,
    pub frame:[f32;4],
    pub baselines:Vec<[[f32;2];2]>,
    pub rows:usize,
    pub overflow:bool,
    pub route:Option<Route>,
    pub missing:u32,
}
fn script(token:&str)->Script{
    token.chars().map(|c|c.script()).find(|s|!matches!(s,Script::Common|Script::Inherited|Script::Unknown)).unwrap_or(Script::Common)
}
fn parts(t:&Spec,line:&str,base:u32,book:&Book<'_>,budget:&mut Budget<'_>)->Result<Vec<Part>>{
    let mut segments=line.grapheme_indices(true).peekable();
    let bidi=BidiInfo::new(line,None);
    let mut out=Vec::new();
    let mut start=base;
    let mut row=None;
    let mut current=Arc::new(t.character.clone());
    let mut prev=Script::Common;
    while let Some((byte,input))=segments.next(){
        if out.len()%64==0{budget.checkpoint(1024)?;}
        let end=start+units(input);
        let index=t.runs.partition_point(|v|v.end<=start);
        let key=t.runs.get(index).filter(|r|r.start<=start).map(|_|index);
        if key!=row{row=key;current=Arc::new(t.character_at(start));}
        let reading=t.ruby.partition_point(|r|r.end<=start);
        let ruby=t.ruby.get(reading).filter(|r|r.start<=start).map(|_|reading);
        let mut token=if input=="\t"{"    ".to_string()}else{input.to_string()};
        let mut mode=Mode::Plain;
        start=end;
        if t.vertical{
            let digit=|s:&str|s.len()==1&&s.as_bytes()[0].is_ascii_digit();
            let joined=t.latin==Latin::Pair&&digit(input)&&segments.peek().is_some_and(|(_,v)|digit(v))
                &&t.runs.get(index).is_none_or(|r|r.end!=end&&r.start!=end)
                &&t.ruby.get(reading).is_none_or(|r|r.end!=end&&r.start!=end);
            if joined&&let Some((_,v))=segments.next(){
                mode=Mode::Pair;token.push_str(v);start+=1;
            }else if t.latin!=Latin::Upright&&input.bytes().all(|v|v.is_ascii_graphic()){
                mode=Mode::Sideways;
            }
        }
        let mut size=current.size;
        if current.baseline!=Baseline::Normal{size*=0.63;}
        if current.caps!=Caps::None{
            let upper=token.to_uppercase();
            if current.caps==Caps::Small&&upper!=token{size*=0.78;}
            token=upper;
        }
        let face=book.choose(&current,&token)?;
        let mut writing=script(&token);
        if writing==Script::Common{writing=prev;}else{prev=writing;}
        let level=if t.vertical{Level::ltr()}else{bidi.levels.get(byte).copied().unwrap_or_else(Level::ltr)};
        out.push(Part{face,style:current.clone(),ruby,mode,level,script:writing,size,token});
    }
    Ok(out)
}
fn shape(parts:&[Part],vertical:bool,book:&Book<'_>,budget:&mut Budget<'_>)->Result<Vec<Cell>>{
    let mut result=Vec::with_capacity(parts.len());
    let mut a=0;
    while a<parts.len(){
        let head=&parts[a];
        let mut b=a+1;
        while b<parts.len()&&head.compatible(&parts[b])&&b-a<4096{b+=1;}
        let face=&book.faces[head.face];
        let mut input=UnicodeBuffer::new();
        for (k,part) in parts[a..b].iter().enumerate(){
            for ch in part.token.chars(){input.add(ch,k as u32);}
        }
        input.set_direction(if head.level.is_rtl(){Direction::RightToLeft}else{Direction::LeftToRight});
        input.guess_segment_properties();
        let mut features=Vec::new();
        if !head.style.kerning{features.push(Feature::new(ttf_parser::Tag::from_bytes(b"kern"),0,..));}
        if head.style.tracking!=0.||vertical{
            features.push(Feature::new(ttf_parser::Tag::from_bytes(b"liga"),0,..));
            features.push(Feature::new(ttf_parser::Tag::from_bytes(b"clig"),0,..));
        }
        if vertical&&head.mode==Mode::Plain{
            features.push(Feature::new(ttf_parser::Tag::from_bytes(b"vert"),1,..));
            features.push(Feature::new(ttf_parser::Tag::from_bytes(b"vrt2"),1,..));
        }
        budget.checkpoint((b-a) as u64*64+8000)?;
        let output=rustybuzz::shape(face,&features,input);
        let count=output.glyph_infos().len();
        if count>32*(b-a)+16{return Err(LIMIT.into());}
        budget.allocate(count*32)?;
        let mut spans=Vec::with_capacity(b-a);
        spans.resize_with(b-a,||(Vec::new(),0f32));
        for (info,pos) in output.glyph_infos().iter().zip(output.glyph_positions()){
            let Some((glyphs,pen))=spans.get_mut(info.cluster as usize)else{return Err(INVALID.into());};
            glyphs.push(Letter{glyph:info.glyph_id as u16,x:*pen+pos.x_offset as f32,y:-pos.y_offset as f32});
            *pen+=pos.x_advance as f32;
        }
        for (j,(glyphs,pen)) in spans.into_iter().enumerate(){
            if glyphs.is_empty(){continue;}
            let p=&parts[a+j];
            let c=&p.style;
            let em=p.size/face.units_per_em() as f32;
            let mut sx=em*c.stretch_x;
            let sy=em*c.stretch_y;
            if p.mode==Mode::Pair&&pen>0.{sx=sx.min(p.size*c.stretch_x/pen);}
            let width=(pen*sx).max(0.);
            let height=p.size*c.stretch_y;
            let advance=if vertical&&p.mode!=Mode::Sideways{height}else{width};
            result.push(Cell{face:p.face,style:c.clone(),glyphs,sx,sy,size:p.size,width,height,advance,
                track:c.tracking*c.size/1000.,mode:p.mode,level:p.level,ruby:p.ruby,initial:p.token.chars().next().unwrap_or(' ')});
        }
        a=b;
    }
    Ok(result)
}
fn anchor(align:Align)->f32{
    match align{Align::Center=>0.5,Align::End|Align::Right=>1.,_=>0.}
}
fn no_break(a:&Cell,b:&Cell)->bool{
    a.style.no_break&&Arc::ptr_eq(&a.style,&b.style)||a.ruby.is_some()&&a.ruby==b.ruby
        ||"（《「『【〈([".contains(a.initial)||"，。！？、；：》）〉」』】,.!?;:)]".contains(b.initial)
}
fn cjk(ch:char)->bool{matches!(ch as u32,0x2e80..=0x9fff|0xac00..=0xd7ff|0xf900..=0xfaff|0xff00..=0xffef)}
fn wrap(row:&[Cell],space:f32)->usize{
    let mut used=0.;
    let mut candidate=0;
    for (i,item) in row.iter().enumerate(){
        if i>0{
            let a=&row[i-1];let b=item;
            let force=no_break(a,b);
            if !force&&(a.initial.is_whitespace()||cjk(a.initial)||cjk(b.initial)||"-‐/".contains(a.initial)){
                candidate=i;
            }
            if used+b.advance>space{
                if candidate!=0{return candidate;}
                if !force{return i;}
            }
        }
        used+=item.step();
    }
    row.len()
}
struct Line{
    cells:Vec<Cell>,para:Paragraph,along:f32,indent:f32,across:f32,cross:f32,last:bool,
}
fn lines(t:&Spec,book:&Book<'_>,budget:&mut Budget<'_>)->Result<(Vec<Line>,f32,f32)>{
    let mut result=Vec::new();
    let mut base=0;
    let mut extent=0f32;
    let mut across=0.;
    let mut natural=0f32;
    let limit=if t.path.is_some(){0.}else if t.vertical{t.box_height}else{t.box_width};
    for p in t.value.split('\n'){
        budget.checkpoint(1000)?;
        let tokens=parts(t,p,base,book,budget)?;
        let shaped=shape(&tokens,t.vertical,book,budget)?;
        let mut iter=shaped.into_iter();
        let para=t.paragraph_at(base);
        across+=para.before;
        let mut first=true;
        loop{
            let indent=para.start_indent+if first{para.first_indent}else{0.};
            first=false;
            let n=if limit>0.{wrap(iter.as_slice(),(limit-indent-para.end_indent).max(1.))}else{iter.len()};
            let mut cells:Vec<_>=iter.by_ref().take(n).collect();
            if cells.iter().any(|c|c.level.is_rtl()){
                let levels:Vec<_>=cells.iter().map(|c|c.level).collect();
                let order=BidiInfo::reorder_visual(&levels);
                let mut old:Vec<_>=cells.drain(..).map(Some).collect();
                for i in order{cells.push(old[i].take().ok_or(INVALID)?);}
            }
            let mut cross=if cells.is_empty(){t.character_at(base).size}else{0f32};
            let mut along=0.;
            for (i,c) in cells.iter().enumerate(){
                cross=cross.max(c.style.size*if t.vertical{c.style.stretch_x}else{c.style.stretch_y});
                if t.vertical&&c.mode!=Mode::Sideways{cross=cross.max(c.width);}
                along+=if i+1==cells.len(){c.advance}else{c.step()};
            }
            let heading=cells.iter().filter_map(|c|c.ruby.map(|r|cross*t.ruby[r].size+c.style.stroke+2.)).fold(0f32,f32::max);
            across+=heading;
            extent=extent.max(across+cross);
            natural=natural.max(along+indent+para.end_indent);
            let last=iter.len()==0;
            result.push(Line{cells,para:para.clone(),along,indent,across,cross,last});
            if result.len()>16384{return Err(LIMIT.into());}
            across+=cross*para.spacing;
            if last{break;}
        }
        across+=para.after;extent+=para.after;base+=units(p)+1;
    }
    Ok((result,natural,extent))
}
fn bar(x:f32,y:f32,w:f32,h:f32)->[Point;4]{
    [Point::new(x,y),Point::new(x+w,y),Point::new(x+w,y+h),Point::new(x,y+h)]
}
fn place(c:Cell,vertical:bool,left:f32,top:f32,cross:f32,at:f32,span:f32)->Placed{
    let shift=c.shift();
    let sideways=vertical&&c.mode==Mode::Sideways;
    let origin=if !vertical{Point::new(left+at,top+cross*0.82-shift)}
        else if sideways{Point::new(left+(cross-c.height)*0.5+c.height*0.18+shift,top+at)}
        else{Point::new(left+(cross-c.width)*0.5+shift,top+at+c.height*0.82)};
    let mut bars=Vec::new();
    let stroke=(c.size*0.055).max(0.7);
    for (enabled,offset) in [(c.style.underline,0.94),(c.style.strike,0.52)]{
        if !enabled{continue;}
        bars.push(if vertical{bar(left+cross*offset+shift,top+at,stroke,span)}
            else{bar(origin.x,origin.y+(offset-0.82)*c.height,span,stroke)});
    }
    let along=if sideways{Point::new(0.,1.)}else{Point::new(1.,0.)};
    Placed{cell:c,origin,along,down:along.normal(),bars}
}
struct BaselineMap<'a>{
    route:&'a Route,fit:bool,vertical:bool,frame:[f32;4],base:f32,
}
impl BaselineMap<'_>{
    fn apply(&self,item:&mut Placed)->bool{
        let index=if self.vertical{1}else{0};
        let scale=if self.fit{(self.route.span/self.frame[index+2]).clamp(0.01,8.)}else{1.};
        let at=if self.vertical{
            item.origin.y+if item.cell.mode==Mode::Sideways{item.cell.width*0.5}else{-item.cell.height*0.32}
        }else{item.origin.x+item.cell.width*0.5-self.frame[0]};
        let pos=at*scale;
        if pos<0.||pos>self.route.span{return false;}
        let (p,axis)=self.route.point(pos);
        let vector=|v:Point|if self.vertical{axis*(v.y*scale)-axis.normal()*v.x}else{axis*(v.x*scale)+axis.normal()*v.y};
        let center=if self.vertical{Point::new(self.base,at)}else{Point::new(self.frame[0]+at,self.base)};
        let map=|v:Point|p+vector(v-center);
        item.origin=map(item.origin);item.along=vector(item.along);item.down=vector(item.down);
        for rect in &mut item.bars{*rect=rect.map(map);}
        true
    }
}
struct Reading{start:f32,end:f32,style:Arc<Character>}
pub(crate) fn build(t:&Spec,book:&Book<'_>,budget:&mut Budget<'_>)->Result<Layout>{
    let n=units(&t.value) as usize+t.ruby.iter().map(|r|units(&r.text) as usize).sum::<usize>();
    if n>MAX_GLYPHS{return Err(LIMIT.into());}
    budget.allocate(n*512+t.runs.len()*640)?;
    let route=t.path.as_ref().map(Route::new).transpose()?;
    let (lines,natural,extent)=lines(t,book,budget)?;
    let v=t.vertical;
    let rtl=t.flow==Flow::Rtl;
    let mut size=if v{[extent,natural]}else{[natural,extent]};
    if let Some(route)=&route{
        if !t.path.as_ref().is_some_and(|p|p.fit){size[usize::from(v)]=route.span;}
    }else{
        if t.box_width>0.{size[0]=t.box_width;}
        if t.box_height>0.{size[1]=t.box_height;}
    }
    let [w,h]=size.map(|value|value.max(1.));
    let x=if v{if rtl{-w}else{0.}}else{-anchor(t.paragraph.align)*w};
    let along=if v{h}else{w};
    let across=if v{w}else{h};
    let slack=across-extent;
    let offset=match t.valign{VerticalAlign::Top=>0.,VerticalAlign::Center=>slack*0.5,VerticalAlign::Bottom=>slack};
    let frame=[x,0.,w,h];
    let straight=route.is_none()&&!t.warp.active()&&lines.len()<=4096;
    let clip=t.clip_box&&(t.box_width>0.||t.box_height>0.);
    let mut result=Layout{frame,rows:lines.len(),cells:Vec::new(),baselines:Vec::new(),overflow:slack< -0.001,route,missing:0};
    let mut first_line=None;
    for row in lines{
        budget.checkpoint(128)?;
        let spare=along-row.indent-row.para.end_indent-row.along;
        if spare< -0.001{result.overflow=true;}
        let justified=row.cells.len()>=2&&(row.para.justify==Justify::All||row.para.justify==Justify::ExceptLast&&!row.last);
        let gap=if justified{spare.max(0.)/(row.cells.len()-1) as f32}else{0.};
        let mut at=row.indent+if justified{0.}else{anchor(row.para.align)*spare};
        let start=at;
        let cross=row.cross;
        let d=offset+row.across;
        let (left,top)=if v{(if rtl{-d-cross}else{d},0.)}else{(x,d)};
        let base=if v{left+cross*0.5}else{top+cross*0.82};
        let initial=*first_line.get_or_insert(base);
        let relative=if v{initial-base}else{base-initial};
        let mut slots:BTreeMap<usize,Reading>=BTreeMap::new();
        let mut placed=Vec::new();
        let count=row.cells.len();
        for (i,cell) in row.cells.into_iter().enumerate(){
            let span=if i+1==count{cell.advance}else{cell.step()+gap};
            if let Some(k)=cell.ruby{
                let end=at+cell.advance;
                slots.entry(k).and_modify(|s|s.end=end).or_insert_with(||Reading{start:at,end,style:cell.style.clone()});
            }
            placed.push(place(cell,v,left,top,cross,at,span));
            at+=span;
        }
        // The common line baseline precedes per-character super/subscript
        // shifts. The center of a vertical column is its alignment axis.
        if straight&&count!=0{
            let visible=!clip||if v{(x..=x+w).contains(&base)}else{(0.0..=h).contains(&base)};
            let (a,b)=if clip{(start.max(0.),at.min(along))}else{(start,at)};
            if visible&&b>a{
                result.baselines.push(if v{[[base,top+a],[base,top+b]]}
                    else{[[left+a,base],[left+b,base]]});
            }
        }
        for (k,slot) in slots{
            let mark=&t.ruby[k];
            let room=(slot.end-slot.start).max(1.);
            let mut size=(cross*mark.size).max(1.);
            if v{size=size.min(room/mark.text.graphemes(true).count().max(1) as f32);}
            let style=Character{size,tracking:0.,stretch_x:1.,stretch_y:1.,underline:false,strike:false,shift:0.,stroke:0.,
                baseline:Baseline::Normal,caps:Caps::None,..(*slot.style).clone()};
            let rt=Spec{character:style,vertical:v,latin:Latin::Upright,..Default::default()};
            let syllables=parts(&rt,&mark.text,0,book,budget)?;
            let mut reading=shape(&syllables,v,book,budget)?;
            let extent=reading.iter().map(|c|c.advance).sum::<f32>();
            let compression=(room/extent.max(1.)).min(1.);
            let mut pos=slot.start+(room-extent*compression)*0.5;
            let x=if !v{left}else if rtl{left+cross+2.}else{left-size-2.};
            let y=if v{top}else{top-size-2.};
            for mut c in reading.drain(..){
                if !v{c.sx*=compression;c.width*=compression;}
                let span=c.advance*compression;
                placed.push(place(c,v,x,y,size,pos,span));
                pos+=span;
            }
        }
        if let (Some(route),Some(settings))=(&result.route,&t.path)&&!placed.is_empty(){
            budget.checkpoint(4096)?;
            let parallel=route.offset(settings.offset+relative);
            let mapper=BaselineMap{route:parallel.as_ref().unwrap_or(route),vertical:v,frame,base,fit:settings.fit};
            placed.retain_mut(|item|{
                if mapper.apply(item){true}else{result.overflow=true;false}
            });
        }
        for item in &placed{
            result.missing+=item.cell.glyphs.iter().filter(|l|l.glyph==0).count() as u32;
        }
        result.cells.append(&mut placed);
    }
    Ok(result)
}
