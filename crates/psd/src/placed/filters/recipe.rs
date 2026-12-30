//! Photoshop filterFX items that can be expressed with the editor's controls.
//! Any unsupported item makes the stack ineligible for native conversion.
use super::*;
use Field::{Bool,Int,List,Object,Real,Text,Unit};
use mousedraw_filters::{Op,Recipe,definition};
const MAP:&[(u16,&str)]=&[
    (1,"BrgC"),(3,"Lvls"),(4,"Crvs"),(11,"Invr"),(18,"GsnB"),(19,"boxblur"),(20,"MtnB"),(21,"RdlB"),
    (23,"surfaceBlur"),(24,"UnsM"),(26,"HghP"),(27,"Mdn "),(28,"Mxm "),(29,"Mnm "),(34,"Msc "),
    (35,"AdNs"),(44,"Twrl"),(45,"Pnch"),(48,"Ofst"),
];
fn identity(name:&str)->i32{
    match name{
        "boxblur"=>697,"surfaceBlur"=>701,
        s=>i32::from_be_bytes(s.as_bytes().try_into().unwrap_or([0;4])),
    }
}
fn list(v:&Field)->Option<&[Field]>{if let List(v)=v{Some(v)}else{None}}
fn value(f:&Fields,key:&str)->Option<f64>{numeric(f.get(key)?)}
fn boolean(f:&Fields,key:&str,default:bool)->Option<bool>{
    match f.get(key){Some(Bool(x))=>Some(*x),None=>Some(default),_=>None}
}
fn num(x:f64)->Field{Int(x.round()as i32)}
fn px(x:f64)->Field{Unit(*b"#Pxl",x)}
fn pct(x:f64)->Field{Unit(*b"#Prc",x)}
fn rgb(c:[u8;3])->Field{
    let data=["Rd  ","Grn ","Bl  "].into_iter().zip(c).map(|(k,n)|(k.into(),Real(f64::from(n)))).collect();
    Object("RGBC".into(),data)
}
fn color(f:&Fields,key:&str,default:[u8;3])->[u8;3]{
    let Some(c)=f.get(key).and_then(object)else{return default;};
    std::array::from_fn(|i|value(c,["Rd  ","Grn ","Bl  "][i]).map_or(default[i],|v|v.round()as u8))
}
fn from_tone(a:&mousedraw_tone::Adjustment)->Option<Recipe>{
    let (code,values)=match a.command{
        83=>(11,vec![]),
        84=>(1,a.values.clone()),
        78 if a.values[5..].chunks_exact(5).all(|c|c==[0.,1.,255.,0.,255.])=>(3,a.values[..5].to_vec()),
        79 if a.alpha_curve.is_empty()&&a.curves[1..].iter().all(|c|c.len()==2&&c[0].input==0&&c[1].input==65535
            &&c[0].output==0&&c[1].output==65535)=>{
            let v=&a.curves[0];
            if v.len()!=5||v[0].output!=0||v[4].output!=65535
                ||!v.iter().zip([0,64,128,192,255]).all(|(p,n)|p.input==word(n)){return None;}
            (4,v[1..4].iter().map(|p|p.output as f64/257.).collect())
        }
        _=>return None,
    };
    Some(Recipe{code,values,fg:a.fg.map(byte),bg:a.bg.map(byte)})
}
fn channel(r:&Recipe)->Field{
    let mut f=Fields::from([("Chnl".into(),Field::Channel("Cmps".into()))]);
    let v=&r.values;
    if r.code==3{
        f.insert("Inpt".into(),List(vec![num(v[0]),num(v[2])]));
        f.insert("Otpt".into(),List(vec![num(v[3]),num(v[4])]));
        f.insert("Gmm ".into(),Real(v[1]));
        Object("LvlA".into(),f)
    }else{
        let points=[0.,v[0],v[1],v[2],255.].into_iter().zip([0.,64.,128.,192.,255.])
            .map(|(y,x)|Object("Pnt ".into(),Fields::from([("Hrzn".into(),Real(x)),("Vrtc".into(),Real(y))]))).collect();
        f.insert("Crv ".into(),List(points));
        Object("CrvA".into(),f)
    }
}
fn arguments(r:&Recipe,[w,h]:Coord)->Option<Fields>{
    let [x,y,z]=[0,1,2].map(|i|r.value(i));
    Some(match r.code{
        1=>Fields::from([("Brgh".into(),num(x)),("Cntr".into(),num(y)),("useLegacy".into(),Bool(false))]),
        3|4=>Fields::from([
            ("Adjs".into(),List(vec![channel(r)])),
            ("presetKind".into(),Field::choice("presetKindType","presetKindCustom")),
        ]),
        11=>Fields::new(),
        18|19|26..=29=>Fields::from([("Rds ".into(),px(x))]),
        20=>Fields::from([("Angl".into(),num(y)),("Dstn".into(),px(x))]),
        21 if y==50.&&z==50.=>Fields::from([
            ("Amnt".into(),num(x)),("BlrM".into(),Field::choice("BlrM","Zm  ")),
            ("BlrQ".into(),Field::choice("BlrQ","Bst ")),
        ]),
        23=>Fields::from([("Rds ".into(),px(x)),("Thsh".into(),num(y))]),
        24=>Fields::from([("Amnt".into(),pct(x)),("Rds ".into(),px(y)),("Thsh".into(),num(z))]),
        34=>Fields::from([("ClSz".into(),px(x))]),
        35=>Fields::from([
            ("Dstr".into(),Field::choice("Dstr","Unfr")),("Mnch".into(),Bool(y>0.)),
            ("Nose".into(),pct(x)),("FlRs".into(),Int(719))
        ]),
        44 if y==100.=>Fields::from([("Angl".into(),num(x))]),
        45=>Fields::from([("Amnt".into(),num(x))]),
        48=>Fields::from([
            ("Hrzn".into(),num(f64::from(w)*x/100.)),("Vrtc".into(),num(f64::from(h)*y/100.)),
            ("Fl  ".into(),Field::choice("FlMd","Wrp ")),
        ]),
        _=>return None,
    })
}
fn encode_step(step:&Step,size:Coord)->Option<Field>{
    if step.focus.is_some()||step.mask.is_some()||step.depth.is_some(){return None;}
    let from;
    let r=match &step.op{Op::Filter(r)=>r,Op::Tone(a)=>{from=from_tone(a)?;&from},_=>return None};
    r.validate().ok()?;
    let &(_,class)=MAP.iter().find(|(n,_)|*n==r.code)?;
    let options=Fields::from([
        ("Opct".into(),pct(step.opacity as f64*100./65535.)),
        ("Md  ".into(),Field::choice("BlnM",comps::name(step.blend.code()))),
    ]);
    let mut f=Fields::from([
        ("Nm  ".into(),Text(step.op.name().into())),("blendOptions".into(),Object("blendOptions".into(),options)),
        ("enab".into(),Bool(step.enabled)),("hasoptions".into(),Bool(r.code!=11)),("filterID".into(),Int(identity(class))),
        ("FrgC".into(),rgb(r.fg)),("BckC".into(),rgb(r.bg)),
    ]);
    if r.code!=11{f.insert("Fltr".into(),Object(class.into(),arguments(r,size)?));}
    Some(Object("filterFX".into(),f))
}
pub(super) fn encode(stack:&Stack,size:Coord)->Option<Field>{
    if stack.editing||stack.steps.is_empty(){return None;}
    let steps=stack.steps.iter().map(|s|encode_step(s,size)).collect::<Option<Vec<_>>>()?;
    let f=Fields::from([
        ("enab".into(),Bool(true)),("validAtPosition".into(),Bool(true)),
        ("filterMaskEnable".into(),Bool(false)),("filterMaskLinked".into(),Bool(true)),
        ("filterMaskExtendWithWhite".into(),Bool(true)),("filterFXList".into(),List(steps)),
    ]);
    Some(Object("filterFXStyle".into(),f))
}
fn pair(f:&Fields,key:&str)->Option<[f64;2]>{
    let Some(v)=f.get(key)else{return Some([0.,255.]);};
    let [left,right]=list(v)?else{return None;};
    Some([numeric(left)?,numeric(right)?])
}
fn channel_args(f:&Fields,code:u16)->Option<Vec<f64>>{
    let [one]=list(f.get("Adjs")?)?else{return None;};
    let row=object(one)?;
    match row.get("Chnl")?{
        Field::Channel(key) if key=="Cmps"=>{}
        Field::Enum(_,key) if key=="Cmps"=>{}
        _=>return None,
    }
    if code==3{
        let [min,max]=pair(row,"Inpt")?;
        let [a,b]=pair(row,"Otpt")?;
        return Some(vec![min,descriptor::number(row,"Gmm ",1.)?,max,a,b]);
    }
    let points=list(row.get("Crv ")?)?;
    if points.len()!=5{return None;}
    let mut v=vec![];
    for (point,x) in points.iter().zip([0.,64.,128.,192.,255.]){
        let p=object(point)?;
        let y=value(p,"Vrtc")?;
        if value(p,"Hrzn")?!=x||((x==0.||x==255.)&&y!=x){return None;}
        if x!=0.&&x!=255.{v.push(y);}
    }
    Some(v)
}
fn values(code:u16,f:&Fields,[w,h]:Coord)->Option<Vec<f64>>{
    let get=|k:&str|value(f,k);
    Some(match code{
        1 if !boolean(f,"useLegacy",false)?=>vec![get("Brgh")?,get("Cntr")?],
        3|4=>channel_args(f,code)?,
        11=>vec![],
        18|19|26..=29=>vec![get("Rds ")?],
        20=>vec![get("Dstn")?,get("Angl")?],
        21 if descriptor::get(f,"BlrM")?=="Zm  "=>vec![get("Amnt")?,50.,50.],
        23=>vec![get("Rds ")?,get("Thsh")?],
        24=>vec![get("Amnt")?,get("Rds ")?,get("Thsh")?],
        34=>vec![get("ClSz")?],
        35 if descriptor::get(f,"Dstr")?=="Unfr"=>{
            vec![get("Nose")?,if boolean(f,"Mnch",false)?{1.}else{0.}]
        }
        44=>vec![get("Angl")?,100.],
        45=>vec![get("Amnt")?],
        48 if descriptor::get(f,"Fl  ")?=="Wrp "=>vec![100.*get("Hrzn")?/f64::from(w),100.*get("Vrtc")?/f64::from(h)],
        _=>return None,
    })
}
fn decode_step(input:&Field,size:Coord,enabled:bool)->Option<Step>{
    let f=object(input)?;
    let Int(id)=f.get("filterID")?else{return None;};
    let &(code,class)=MAP.iter().find(|(_,name)|identity(name)==*id)?;
    let mut r=definition(code)?.defaults(color(f,"FrgC",[0;3]),color(f,"BckC",[255;3]));
    if code!=11{
        let Object(name,parameters)=f.get("Fltr")?else{return None;};
        if name!=class{return None;}
        r.values=values(code,parameters,size)?;
    }
    r.validate().ok()?;
    let mut step=Step::new(Op::Filter(r),None);
    if let Some(options)=f.get("blendOptions"){
        let options=object(options)?;
        if let Some(name)=descriptor::get(options,"Md  "){
            step.blend=Blend::from_code(comps::mode(name)?)?;
        }
        let n=descriptor::number(options,"Opct",100.)?;
        if !(0.0..=100.).contains(&n){return None;}
        step.opacity=(n*65535./100.).round()as u16;
    }
    step.enabled=enabled&&boolean(f,"enab",true)?;
    Some(step)
}
pub(super) fn decode(fx:&Field,size:Coord)->Option<Vec<Step>>{
    let f=object(fx)?;
    if boolean(f,"filterMaskEnable",false)?||!boolean(f,"validAtPosition",true)?{return None;}
    let items=list(f.get("filterFXList")?)?;
    if !(1..=mousedraw_filters::STEPS).contains(&items.len()){return None;}
    let enabled=boolean(f,"enab",true)?;
    items.iter().map(|item|decode_step(item,size,enabled)).collect()
}
