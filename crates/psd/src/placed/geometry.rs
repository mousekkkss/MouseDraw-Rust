use super::*;
pub type Matrix=[f64;9];
pub fn corners(size:Coord,m:Matrix)->Option<[f64;8]>{
    let [a,b,c,d,e,f,g,h,i]=m;
    let [w,ymax]=size.map(f64::from);
    let determinant=a*(e*i-f*h)+b*(f*g-d*i)+c*(d*h-e*g);
    if !determinant.is_finite()||determinant.abs()<1e-14{return None;}
    let mut result=[0.;8];
    for (p,[x,y]) in result.chunks_exact_mut(2).zip([[0.,0.],[w,0.],[w,ymax],[0.,ymax]]){
        let z=g*x+h*y+i;
        if z*i<=1e-14{return None;}
        p[0]=(a*x+b*y+c)/z;p[1]=(d*x+e*y+f)/z;
    }
    result.iter().all(|n|n.is_finite()&&n.abs()<=1e7).then_some(result)
}
pub fn placement(size:Coord,quad:&Field)->Option<Matrix>{
    let Field::List(items)=quad else{return None;};
    if items.len()!=8{return None;}
    let mut q=[0.;8];
    for (p,x) in q.iter_mut().zip(items){*p=numeric(x)?;}
    let [x0,y0,x1,y1,x2,y2,x3,y3]=q;
    let rx=x0-x1+x2-x3;let ry=y0-y1+y2-y3;
    let a=x1-x2;let b=x3-x2;let c=y1-y2;let d=y3-y2;
    let det=a*d-b*c;
    if det.abs()<1e-14{return None;}
    let g=(rx*d-ry*b)/det;
    let h=(a*ry-c*rx)/det;
    let [w,height]=size.map(f64::from);
    let m=[(x1*(1.+g)-x0)/w,(x3*(1.+h)-x0)/height,x0,
        (y1*(1.+g)-y0)/w,(y3*(1.+h)-y0)/height,y0,g/w,h/height,1.];
    corners(size,m)?.iter().zip(q).all(|(a,b)|(a-b).abs()<1e-6).then_some(m)
}
pub fn plain_warp(fields:&Fields,size:Coord)->bool{
    if fields.contains_key("quiltWarp"){return false;}
    let Some(warp)=fields.get("warp").and_then(object)else{return true;};
    let style=descriptor::get(warp,"warpStyle").unwrap_or("warpNone");
    if !matches!(style,"warpNone"|"warpCustom"){return false;}
    if ["warpValue","warpPerspective","warpPerspectiveOther"].iter().any(|&k|
        descriptor::number(warp,k,0.).is_none_or(|n|n.abs()>1e-9)){return false;}
    let Some(mesh)=warp.get("customEnvelopeWarp").and_then(object)
        .and_then(|f|f.get("meshPoints")).and_then(object)else{return style=="warpNone";};
    for (key,axis,step) in [("Hrzn",0,1usize),("Vrtc",1,4)]{
        let Some(Field::List(v))=mesh.get(key)else{return false;};
        if v.len()!=16||v.iter().enumerate().any(|(i,x)|{
            let target=(i/step%4)as f64*f64::from(size[axis])/3.;
            numeric(x).is_none_or(|n|(target-n).abs()>1e-4)
        }){return false;}
    }
    true
}
pub fn identity_warp([w,h]:Coord)->Field{
    let bounds=Fields::from([
        ("Left".into(),Field::Unit(*b"#Pxl",0.)),("Top ".into(),Field::Unit(*b"#Pxl",0.)),
        ("Rght".into(),Field::Unit(*b"#Pxl",w as f64)),("Btom".into(),Field::Unit(*b"#Pxl",h as f64)),
    ]);
    Field::Object("warp".into(),Fields::from([
        ("warpStyle".into(),Field::choice("warpStyle","warpNone")),
        ("warpRotate".into(),Field::choice("Ornt","Hrzn")),
        ("warpValue".into(),Field::Real(0.)),("warpPerspective".into(),Field::Real(0.)),
        ("warpPerspectiveOther".into(),Field::Real(0.)),
        ("bounds".into(),Field::Object("Rctn".into(),bounds)),("uOrder".into(),Field::Int(4)),("vOrder".into(),Field::Int(4)),
    ]))
}
