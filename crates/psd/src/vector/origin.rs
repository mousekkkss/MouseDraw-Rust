//! Live shape controls (vogk). Never let an obsolete transform or radius
//! replace the actual Bézier path saved by another editor.
use super::*;
use descriptor::{self as desc,Field,Fields};
use path::{Affine,Primitive,Kind};

const CORNERS:[&str;4]=["topLeft","topRight","bottomRight","bottomLeft"];
const MATRIX:[&str;6]=["xx","xy","yx","yy","tx","ty"];
const LIMITS:[&str;4]=["Left","Top ","Rght","Btom"];
const LIST:&str="keyDescriptorList";

fn xy(p:Point)->Field{
    Field::Object("Pnt ".into(),Fields::from([
        ("Hrzn".into(),Field::Real(p.x)),("Vrtc".into(),Field::Real(p.y))
    ]))
}
fn quad(class:&str,names:[&str;4],values:[f64;4])->Field{
    let mut fields=Fields::from([("unitValueQuadVersion".into(),Field::Int(1))]);
    for (k,n) in names.into_iter().zip(values){fields.insert(k.into(),Field::Unit(*b"#Pxl",n));}
    Field::Object(class.into(),fields)
}
fn agrees(p:&Primitive,c:&Curve,tolerance:f64)->bool{
    if !p.valid()||matches!(p.kind,Kind::CustomShape|Kind::Arrow)||p.smooth&&p.kind==Kind::Star{return false;}
    let Ok(check)=p.build("check")else{return false;};
    let n=c.nodes.len();
    if n<2||check.nodes.len()!=n||check.closed!=c.closed{return false;}
    let near=|a:Point,b:Point|(a-b).norm()<=tolerance;
    let Some(first)=check.nodes.iter().position(|n|near(n.at,c.nodes[0].at))else{return false;};
    [false,true].into_iter().any(|rev|{
        c.nodes.iter().enumerate().all(|(i,node)|{
            let k=if rev{(n+first-i)%n}else{(first+i)%n};
            let src=&check.nodes[k];
            near(src.at,node.at)&&near(if rev{src.exit}else{src.enter},node.enter)&&near(if rev{src.enter}else{src.exit},node.exit)
        })
    })
}
fn geometry(c:&Curve,dpi:f64)->Option<Fields>{
    let p=c.shape.as_ref()?;
    if !agrees(p,c,1e-6){return None;}
    let kind=match p.kind{
        Kind::Rect if p.corners.iter().any(|v|*v>0.)=>2,
        Kind::Rect=>1,Kind::Line=>4,Kind::Ellipse=>5,Kind::Star=>8,_=>return None,
    };
    let matrix=MATRIX.into_iter().zip(p.matrix.0).map(|(k,v)|(k.into(),Field::Real(v))).collect();
    let mut f=Fields::from([
        ("keyOriginType".into(),Field::Int(kind)),("keyOriginResolution".into(),Field::Real(dpi)),
        ("keyOriginShapeBBox".into(),quad("unitRect",LIMITS,[0.,0.,p.w,p.h])),
        ("Trnf".into(),Field::Object("Trnf".into(),matrix)),
    ]);
    if p.kind==Kind::Line{
        f.insert("keyOriginLineStart".into(),xy(Point::ZERO));
        f.insert("keyOriginLineEnd".into(),xy(Point::new(p.w,0.)));
        f.insert("keyOriginLineWeight".into(),Field::Real(c.width));
        for k in ["keyOriginLineArrowSt","keyOriginLineArrowEnd"]{f.insert(k.into(),Field::Bool(false));}
    }else{
        let corners=["rectangleCornerA","rectangleCornerB","rectangleCornerC","rectangleCornerD"]
            .into_iter().zip([Point::ZERO,Point::new(p.w,0.),Point::new(p.w,p.h),Point::new(0.,p.h)])
            .map(|(k,v)|(k.into(),xy(p.matrix.map(v)))).collect();
        f.insert("keyOriginBoxCorners".into(),Field::Object("null".into(),corners));
        if p.kind==Kind::Rect{f.insert("keyOriginRRectRadii".into(),quad("radii",CORNERS,p.corners));}
        if p.kind==Kind::Star{
            f.insert("keyOriginPolySides".into(),Field::Int(p.sides as i32));
            f.insert("keyOriginPolyCornerRadius".into(),Field::Real(p.radius));
            f.insert("keyOriginPolyStarRatio".into(),Field::Unit(*b"#Prc",p.inset));
        }
    }
    Some(f)
}
pub(super) fn fields(v:&Paths,dpi:f64)->Option<Fields>{
    if !v.items.iter().any(|c|c.shape.is_some()){return None;}
    let mut any=false;
    let mut list=Vec::with_capacity(v.items.len());
    for (i,c) in v.items.iter().enumerate(){
        let mut map=geometry(c,dpi).unwrap_or_default();
        let invalid=map.is_empty();
        any|=!invalid;
        map.insert("keyShapeInvalidated".into(),Field::Bool(invalid));
        map.insert("keyOriginIndex".into(),Field::Int(i as i32));
        list.push(Field::Object("null".into(),map));
    }
    any.then(||Fields::from([(LIST.into(),Field::List(list))]))
}
pub(super) fn tag(v:&Paths,dpi:f64)->Vec<u8>{
    let Some(f)=fields(v,dpi)else{return Vec::new();};
    let mut data=1u32.to_be_bytes().to_vec();
    desc::write(&mut data,"null",&f);
    data.resize(data.len().next_multiple_of(4),0);
    data
}

fn values<const N:usize>(f:&Fields,keys:[&str;N])->Option<[f64;N]>{
    let mut result=[0.;N];
    for (k,n) in keys.into_iter().zip(result.iter_mut()){
        *n=desc::number(f,k,f64::NAN)?;
        if !n.is_finite(){return None;}
    }
    Some(result)
}
fn primitive(f:&Fields)->Option<Primitive>{
    if matches!(f.get("keyShapeInvalidated"),Some(Field::Bool(true))){return None;}
    let transform=if let Some(t)=styles::object(f,"Trnf"){Affine(values(t,MATRIX)?)}else{Affine::IDENTITY};
    let Field::Int(code)=f.get("keyOriginType")?else{return None;};
    let kind=match *code{1|2=>Kind::Rect,4=>Kind::Line,5=>Kind::Ellipse,8=>Kind::Star,_=>return None};
    let mut model=if kind==Kind::Line{
        let point=|name|->Option<Point>{Some(Point::from(values(styles::object(f,name)?,["Hrzn","Vrtc"])?))};
        Primitive::new(kind,point("keyOriginLineStart")?,point("keyOriginLineEnd")?)
    }else{
        let [x,y,u,v]=values(styles::object(f,"keyOriginShapeBBox")?,LIMITS)?;
        Primitive::new(kind,Point::new(x,y),Point::new(u,v))
    };
    model.matrix=model.matrix.then(transform);
    if kind==Kind::Rect&&let Some(r)=styles::object(f,"keyOriginRRectRadii"){
        model.corners=values(r,CORNERS)?;
    }
    if kind==Kind::Star{
        let Field::Int(sides)=f.get("keyOriginPolySides")?else{return None;};
        model.sides=usize::try_from(*sides).ok()?;
        model.inset=desc::number(f,"keyOriginPolyStarRatio",100.)?;
        model.radius=desc::number(f,"keyOriginPolyCornerRadius",0.)?;
    }
    model.valid().then_some(model)
}
pub(super) fn restore(paths:&mut Paths,dict:&Fields,size:[u32;2]){
    let Some(Field::List(entries))=dict.get(LIST)else{return;};
    if entries.len()>path::MAX_CURVES{return;}
    let tolerance=1e-5+f64::from(size[0].max(size[1]))/FIX;
    for (index,v) in entries.iter().enumerate(){
        let Some(f)=styles::record(v)else{continue;};
        let pos=if let Some(Field::Int(i))=f.get("keyOriginIndex"){*i as usize}else{index};
        if let Some(c)=paths.items.get_mut(pos)&&let Some(p)=primitive(f)&&agrees(&p,c,tolerance){
            c.shape=Some(p);
        }
    }
}
pub(super) fn read(paths:&mut Paths,raw:&[u8],size:[u32;2]){
    if let Some(bytes)=raw.strip_prefix(&1u32.to_be_bytes())
        &&let Some((_,dict))=desc::Reader::new(bytes).descriptor(){
        restore(paths,&dict,size);
    }
}
