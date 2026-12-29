//! Conservative horizontal TySh interop. Raster pages always take precedence
//! over a missing font, unsupported text-on-path record or invalid descriptor.
use super::{descriptor::{self as desc,Fields,Field},engine,object,*};
use mousedraw_canvas::effect;
use mousedraw_typography as ty;
use serde_json::{Value,json};
use sha2::{Digest,Sha256};

const WARPS:[&str;16]=["warpNone","warpArc","warpArcLower","warpArcUpper","warpArch","warpBulge","warpShellLower",
    "warpShellUpper","warpFlag","warpWave","warpFish","warpRise","warpFisheye","warpInflate","warpSqueeze","warpTwist"];
const CAP:usize=object::CAP;
const RUNS:usize=384;
pub(super) const PIXELS:&str="部分文字含竖排、路径、注音、半透明或其他特殊效果，外部编辑器将显示像素图层";
pub(super) const EDITABLE:&str="已读取可编辑的 Photoshop 横排文字，重新排版时字体和字距可能变化，当前像素已保留";

fn ps_name(font:&str)->Option<String>{
    let native=match font{
        "sans-serif"|"system-ui"=>"ArialMT","serif"=>"TimesNewRomanPSMT","monospace"=>"CourierNewPSMT",
        _=>font.strip_prefix("MDLocal_").and_then(|s|s.split_once('_')).map_or(font,|(_,suffix)|suffix),
    };
    if native.is_empty()||native.len()>255||native.chars().any(char::is_control){return None;}
    Some(native.to_owned())
}
fn color(s:&str)->Option<Value>{
    let [r,g,b]=ty::rgb(s)?.map(|n|f64::from(n)/255.);
    Some(json!({"Type":1,"Values":[1.0,r,g,b]}))
}
fn style(c:&ty::Character,p:&ty::Paragraph,fonts:&mut Vec<String>)->Option<Value>{
    if c.opacity!=1.{return None;}
    let name=ps_name(&c.font)?;
    let i=if let Some(i)=fonts.iter().position(|f|*f==name){i}else{
        if fonts.len()>=64{return None;}
        fonts.push(name);fonts.len()-1
    };
    let caps=match c.caps{ty::Caps::All=>2,ty::Caps::Small=>1,ty::Caps::None=>0};
    let baseline=match c.baseline{ty::Baseline::Super=>1,ty::Baseline::Sub=>2,ty::Baseline::Normal=>0};
    Some(json!({
        "Font":i,"FontSize":c.size,"FauxBold":c.weight,"FauxItalic":c.italic,
        "AutoLeading":false,"Leading":c.size*p.spacing,"HorizontalScale":c.stretch_x,"VerticalScale":c.stretch_y,
        "Tracking":c.tracking.round() as i32,"Kerning":0,"AutoKerning":c.kerning,"BaselineShift":c.shift,
        "FontCaps":caps,"FontBaseline":baseline,"Underline":c.underline,"Strikethrough":c.strike,
        "Ligatures":true,"NoBreak":c.no_break,"FillFlag":true,"StrokeFlag":c.stroke>0.,
        "FillColor":color(&c.color)?,"StrokeColor":color(&c.outline)?,"OutlineWidth":c.stroke*2.0,"FillFirst":false
    }))
}
fn paragraph(p:&ty::Paragraph)->Value{
    let align=match p.align{ty::Align::Right|ty::Align::End=>1,ty::Align::Center=>2,_=>0};
    let index=match p.justify{ty::Justify::None=>align,ty::Justify::ExceptLast=>align+3,ty::Justify::All=>6};
    json!({"Justification":index,"FirstLineIndent":p.first_indent,"StartIndent":p.start_indent,"EndIndent":p.end_indent,
        "SpaceBefore":p.before,"SpaceAfter":p.after,"AutoHyphenate":false,"AutoLeading":p.spacing,
        "WordSpacing":[0.8,1.0,1.33],"LetterSpacing":[0.0,0.0,0.0],"GlyphSpacing":[1.0,1.0,1.0]})
}
fn baseline(t:&ty::Spec)->f32{
    let c=t.character_at(0);t.paragraph_at(0).before+c.size*c.stretch_y*0.82
}
fn engine_data(t:&ty::Spec,value:&str,top:f32)->Option<Vec<u8>>{
    if t.runs.len()+t.paragraphs.len()>RUNS||value.len()>65536{return None;}
    let mut fonts=vec![];
    let normal=style(&t.character,&t.paragraph,&mut fonts)?;
    let standard=paragraph(&t.paragraph);
    let count=ty::units(value);
    let mut cuts=vec![0,count];
    for run in &t.runs{cuts.extend([run.start,run.end]);}
    for run in &t.paragraphs{cuts.extend([run.start,run.end]);}
    cuts.sort_unstable();cuts.dedup();
    if cuts.len()>RUNS+1{return None;}
    let mut chars=Vec::new();
    let mut lengths=Vec::new();
    for range in cuts.windows(2){
        let a=range[0];let b=range[1];
        let data=style(&t.character_at(a),&t.paragraph_at(a),&mut fonts)?;
        chars.push(json!({"StyleSheet":{"StyleSheetData":data}}));
        lengths.push(b-a+u32::from(b==count));
    }
    let mut paragraphs=vec![];let mut spans=vec![];
    let mut start=0;
    for line in value.split('\r'){
        if paragraphs.len()>=RUNS{return None;}
        let props=paragraph(&t.paragraph_at(start));
        let size=ty::units(line)+1;
        paragraphs.push(json!({"ParagraphSheet":{"DefaultStyleSheet":0,"Properties":props},
            "Adjustments":{"Axis":[1.0,0.0,1.0],"XY":[0.0,0.0]}}));
        spans.push(size);start+=size;
    }
    let fonts:Vec<_>=fonts.iter().map(|s|json!({"Name":s,"Script":0,"FontType":0,"Synthetic":0})).collect();
    let resource=json!({
        "TheNormalParagraphSheet":0,"TheNormalStyleSheet":0,"FontSet":fonts,
        "StyleSheetSet":[{"Name":"Normal","StyleSheetData":normal}],
        "ParagraphSheetSet":[{"Name":"Normal","DefaultStyleSheet":0,"Properties":standard}],
        "SuperscriptSize":0.63,"SuperscriptPosition":0.38,"SubscriptSize":0.63,"SubscriptPosition":0.22,"SmallCapSize":0.7
    });
    let shape=if t.box_width>0.||t.box_height>0.{1}else{0};
    let cookie=if shape==0{json!({"ShapeType":0,"PointBase":[0.0,0.0]})}else{
        json!({"ShapeType":1,"BoxBounds":[0.0,-top,t.box_width,t.box_height-top]})
    };
    let engine=json!({
        "EngineDict":{
            "Editor":{"Text":format!("{value}\r")},
            "StyleRun":{"RunLengthArray":lengths,"RunArray":chars,"IsJoinable":2,
                "DefaultRunData":{"StyleSheet":{"StyleSheetData":{}}}},
            "ParagraphRun":{"RunLengthArray":spans,"RunArray":paragraphs,"IsJoinable":1,
                "DefaultRunData":{"ParagraphSheet":{"DefaultStyleSheet":0,"Properties":{}},"Adjustments":{"Axis":[1,0,1],"XY":[0,0]}}},
            "AntiAlias":3,"UseFractionalGlyphWidths":true,
            "Rendered":{"Version":1,"Shapes":{"WritingDirection":0,"Children":[{
                "ShapeType":shape,"Procession":0,"Lines":{"WritingDirection":0,"Children":[]},"Cookie":{"Photoshop":cookie}
            }]}}
        },
        "ResourceDict":resource,"DocumentResources":resource
    });
    engine::encode(&engine)
}
pub(super) fn encode(l:&Layer,index:i32,free:usize)->Option<Vec<u8>>{
    if !ty::is_text(l)||effect::has_stack(l)||free<4<<20{return None;}
    let t=ty::read(l).ok()?;
    if t.vertical||t.value.is_empty()||t.value.contains('\r')||t.path.is_some()||!t.ruby.is_empty(){return None;}
    let [a,b,c,d]=t.matrix;
    let top=baseline(&t);
    let mut data=1u16.to_be_bytes().to_vec();
    for v in [a,b,c,d,t.x+c*top,t.y+d*top]{data.extend_from_slice(&f64::from(v).to_be_bytes());}
    let value=t.value.replace('\n',"\r");
    let raw=engine_data(&t,&value,top)?;
    let content=Fields::from([
        ("Txt ".into(),Field::Text(value)),
        ("textGridding".into(),Field::choice("textGridding","None")),
        ("AntA".into(),Field::choice("Annt","AnSm")),
        ("Ornt".into(),Field::choice("Ornt","Hrzn")),
        ("TextIndex".into(),Field::Int(index)),
        ("EngineData".into(),Field::Data(raw)),
    ]);
    data.extend_from_slice(&50u16.to_be_bytes());
    desc::write(&mut data,"TxLr",&content);
    let warp=Fields::from([
        ("warpStyle".into(),Field::choice("warpStyle",WARPS[t.warp.style as usize])),
        ("warpValue".into(),Field::Real(f64::from(t.warp.bend)*100.)),
        ("warpPerspective".into(),Field::Real(f64::from(t.warp.horizontal)*100.)),
        ("warpPerspectiveOther".into(),Field::Real(f64::from(t.warp.vertical)*100.)),
        ("warpRotate".into(),Field::choice("Ornt",if t.warp.axis==ty::Axis::Vertical{"Vrtc"}else{"Hrzn"})),
    ]);
    data.extend_from_slice(&1u16.to_be_bytes());
    desc::write(&mut data,"warp",&warp);
    // Common readers disagree on the scalar type of the trailing rectangle.
    // BoxBounds above holds exact dimensions. An empty rectangle is valid in both.
    data.extend_from_slice(&[0;16]);
    if data.len()%2!=0{data.push(0);}
    (data.len()<=CAP&&data.len()*32<=free).then_some(data)
}

fn n(v:&Value,key:&str,default:f32)->f32{v[key].as_f64().map_or(default,|v|v as f32)}
fn flag(v:&Value,key:&str,default:bool)->bool{v[key].as_bool().unwrap_or(default)}
fn rgb(v:&Value)->Option<String>{
    let a=v["Values"].as_array()?;
    let byte=|i:usize|a.get(i)?.as_f64().map(|v|(v*255.).round() as u8);
    let values=match v["Type"].as_i64().unwrap_or(1){
        1=>[byte(1)?,byte(2)?,byte(3)?],0=>[byte(1)?;3],_=>return None,
    };
    Some(ty::hex(values))
}
fn character(v:&Value,fonts:&[Value])->Option<ty::Character>{
    let index=usize::try_from(v["Font"].as_u64().unwrap_or(0)).ok()?;
    let font=fonts.get(index)?["Name"].as_str()?;
    if font.is_empty()||font.len()>640||!flag(v,"FillFlag",true){return None;}
    let lower=font.to_ascii_lowercase();
    let c=ty::Character{
        font:font.to_owned(),size:n(v,"FontSize",32.),
        weight:flag(v,"FauxBold",false)||lower.ends_with("-bold"),
        italic:flag(v,"FauxItalic",false)||lower.ends_with("italic"),
        color:rgb(&v["FillColor"]).unwrap_or_else(||"#000000".into()),
        outline:rgb(&v["StrokeColor"]).unwrap_or_else(||"#ffffff".into()),
        stroke:if flag(v,"StrokeFlag",false){n(v,"OutlineWidth",2.)/2.}else{0.},
        shift:n(v,"BaselineShift",0.),tracking:n(v,"Tracking",0.),
        stretch_x:n(v,"HorizontalScale",1.),stretch_y:n(v,"VerticalScale",1.),
        underline:flag(v,"Underline",false),strike:flag(v,"Strikethrough",false),
        kerning:flag(v,"AutoKerning",true),no_break:flag(v,"NoBreak",false),
        caps:match v["FontCaps"].as_i64(){Some(2)=>ty::Caps::All,Some(1)=>ty::Caps::Small,_=>ty::Caps::None},
        baseline:match v["FontBaseline"].as_i64(){Some(1)=>ty::Baseline::Super,Some(2)=>ty::Baseline::Sub,_=>ty::Baseline::Normal},
        ..Default::default()
    };
    Some(c)
}
fn para(v:&Value,leading:Option<f32>)->ty::Paragraph{
    let code=v["Justification"].as_i64().unwrap_or(0);
    ty::Paragraph{
        align:match code{1|4=>ty::Align::Right,2|5=>ty::Align::Center,_=>ty::Align::Left},
        justify:match code{3..=5=>ty::Justify::ExceptLast,6=>ty::Justify::All,_=>ty::Justify::None},
        spacing:leading.unwrap_or_else(||n(v,"AutoLeading",1.25)),
        start_indent:n(v,"StartIndent",0.),end_indent:n(v,"EndIndent",0.),first_indent:n(v,"FirstLineIndent",0.),
        before:n(v,"SpaceBefore",0.),after:n(v,"SpaceAfter",0.),
    }
}
fn ranges(v:&Value,total:u32)->Option<Vec<(u32,u32,&Value)>>{
    let array=v["RunArray"].as_array()?;
    let lengths=v["RunLengthArray"].as_array()?;
    if array.len()!=lengths.len()||array.is_empty()||array.len()>RUNS{return None;}
    let mut pos=0u32;let mut result=vec![];
    for (item,len) in array.iter().zip(lengths){
        let x=u32::try_from(len.as_u64()?).ok()?;
        let end=pos.checked_add(x)?;
        if end>total.saturating_add(2){return None;}
        if pos<end.min(total){result.push((pos,end.min(total),item));}
        pos=end;
    }
    if pos<total||result.is_empty(){return None;}
    Some(result)
}
fn unpack(raw:&[u8],t:&mut ty::Spec)->Option<f32>{
    let dict=engine::decode(raw)?;
    let engine=&dict["EngineDict"];
    let resources=&dict["ResourceDict"];
    let raw_text=engine["Editor"]["Text"].as_str()?;
    if raw_text.trim_end_matches('\r').replace('\r',"\n")!=t.value.trim_end_matches('\n'){return None;}
    let fonts=resources["FontSet"].as_array()?;
    if fonts.is_empty()||fonts.len()>256{return None;}
    let total=ty::units(&t.value);
    let mut leading=vec![];
    let normal=resources["TheNormalStyleSheet"].as_u64().unwrap_or(0) as usize;
    let base=&resources["StyleSheetSet"][normal]["StyleSheetData"];
    for (start,end,run) in ranges(&engine["StyleRun"],total)?{
        let mut v=run["StyleSheet"]["StyleSheetData"].clone();
        if let Some(defaults)=base.as_object(){
            let row=v.as_object_mut()?;
            for key in ["Font","FontSize","FillColor","StrokeColor","AutoKerning","FauxBold","FauxItalic","HorizontalScale","VerticalScale"]{
                if !row.contains_key(key)&&let Some(value)=defaults.get(key){row.insert(key.to_owned(),value.clone());}
            }
        }
        let c=character(&v,fonts)?;
        let line=n(&v,"Leading",0.);
        let ratio=if !flag(&v,"AutoLeading",false)&&line>0.{Some(line/c.size)}else{None};
        leading.push((start,ratio));
        if start==0{t.character=c;}else{
            let style=ty::CharacterPatch::between(&t.character,&c);
            if !style.empty(){t.runs.push(ty::Run{start,end,style});}
        }
    }
    for (start,end,run) in ranges(&engine["ParagraphRun"],total)?{
        let step=leading.iter().rev().find(|(from,_)|*from<=start).and_then(|(_,p)|*p);
        let p=para(&run["ParagraphSheet"]["Properties"],step);
        if start==0{t.paragraph=p;}else{
            let style=ty::ParagraphPatch::between(&t.paragraph,&p);
            if !style.empty(){t.paragraphs.push(ty::Run{start,end,style});}
        }
    }
    let box_data=&engine["Rendered"]["Shapes"]["Children"][0]["Cookie"]["Photoshop"];
    if let Some(values)=box_data["BoxBounds"].as_array(){
        let at=|i:usize|values.get(i)?.as_f64().map(|v|v as f32);
        t.box_width=at(2)?-at(0)?;
        t.box_height=at(3)?-at(1)?;
        t.clip_box=t.box_width>0.&&t.box_height>0.;
        Some(-at(1)?)
    }else{Some(baseline(t))}
}
pub(super) fn decode(raw:&[u8],free:usize)->Option<ty::Spec>{
    if raw.len()>CAP||raw.len().saturating_mul(32).saturating_add(65536)>free{return None;}
    let mut parser=desc::Reader::new(raw);
    if parser.u16()?!=1{return None;}
    let mut t=ty::Spec::default();
    for v in &mut t.matrix{*v=parser.float()? as f32;}
    let x=parser.float()? as f32;
    let y=parser.float()? as f32;
    if parser.u16()?!=50{return None;}
    let (_,text)=parser.descriptor()?;
    if desc::get(&text,"Ornt").is_some_and(|s|s!="Hrzn")
        ||["TxPT","TxPR","TxMP"].iter().any(|key|text.contains_key(*key)){return None;}
    t.value=desc::get(&text,"Txt ")?.replace('\r',"\n");
    if t.value.trim().is_empty(){return None;}
    if parser.u16()?!=1{return None;}
    let (_,warp)=parser.descriptor()?;
    let name=desc::get(&warp,"warpStyle").unwrap_or("warpNone");
    let style=ty::Envelope::ALL[WARPS.iter().position(|s|*s==name)?];
    let percent=|key:&str|desc::number(&warp,key,0.).map(|v|(v/100.) as f32);
    t.warp=ty::Warp{
        style,bend:percent("warpValue")?,horizontal:percent("warpPerspective")?,vertical:percent("warpPerspectiveOther")?,
        axis:if desc::get(&warp,"warpRotate")==Some("Vrtc"){ty::Axis::Vertical}else{ty::Axis::Horizontal},
    };
    let Field::Data(body)=text.get("EngineData")?else{return None;};
    let leading=unpack(body,&mut t)?;
    t.x=x-t.matrix[2]*leading;
    t.y=y-t.matrix[3]*leading;
    t.validate().ok()?;
    Some(t)
}
pub(super) fn wrap(native:&[u8],extension:&[u8])->Option<Vec<u8>>{
    if 36+extension.len()>CAP{return None;}
    let mut result=b"MDT1".to_vec();
    result.extend_from_slice(&Sha256::digest(native));
    result.extend_from_slice(extension);Some(result)
}
pub(super) fn unwrap<'a>(native:Option<&[u8]>,data:&'a [u8])->Option<&'a [u8]>{
    if data.starts_with(b"MDT1"){
        if data.len()<=36||Sha256::digest(native?)[..]!=data[4..36]{return None;}
        return Some(&data[36..]);
    }
    if native.is_some(){return None;}
    Some(data)
}
