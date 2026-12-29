//! Deliberately static SVG subset. There is no URL resolver or execution
//! environment. Unsupported geometry is rejected instead of silently dropped.
use super::*;
use roxmltree::{Node as Xml,ParsingOptions};
use svgtypes::{SimplePathSegment as Cmd,SimplifyingPathParser};
use std::fmt::Write as _;
const INVALID_SVG:&str="SVG 形状无效或超出安全范围";
const EXTERNAL:&str="请选择仅含本地矢量轮廓和纯色样式的 SVG 文件";
const LIMIT:usize=4<<20;
fn number(s:&str)->Result<f64>{
    let s=s.trim();let v=s.strip_suffix("px").unwrap_or(s).parse::<f64>().map_err(|_|INVALID_SVG)?;
    if !v.is_finite()||v.abs()>1e7{return Err(INVALID_SVG.into());}Ok(v)
}
fn paint(s:&str)->Result<Option<(String,f64)>>{
    if s=="none"{return Ok(None);}
    let v=s.parse::<svgtypes::Color>().map_err(|_|EXTERNAL)?;
    Ok(Some((hex([v.red,v.green,v.blue].map(|n|n as u16*257)),v.alpha as f64/255.)))
}
#[derive(Clone)]
struct StyleState{
    transform:Affine,fill:Option<(String,f64)>,line:Option<(String,f64)>,
    alpha:f64,fa:f64,sa:f64,width:f64,rule:Rule,cap:Cap,join:Join,
}
impl Default for StyleState{
    fn default()->Self{
        Self{transform:Affine::IDENTITY,fill:Some(("#000000".into(),1.)),line:None,alpha:1.,fa:1.,sa:1.,width:1.,
            rule:Rule::Nonzero,cap:Cap::Butt,join:Join::Miter}
    }
}
impl StyleState{
    fn local(&self,node:Xml<'_,'_>)->Result<Option<Self>>{
        let mut s=self.clone();
        let mut opacity=1.;
        let attrs=node.attributes().map(|a|(a.name(),a.value()));
        let styles=node.attribute("style").unwrap_or_default().split(';').filter_map(|v|v.split_once(':'));
        for (k,v) in attrs.chain(styles){
            let k=k.trim();let v=v.trim();
            if k=="href"||k=="src"||k.starts_with("on")||v.contains("url("){return Err(EXTERNAL.into());}
            match k{
                "display" if v=="none"=>return Ok(None),
                "visibility" if v=="hidden"=>return Ok(None),
                "fill"=>s.fill=paint(v)?,"stroke"=>s.line=paint(v)?,
                "stroke-width"=>s.width=number(v)?.clamp(0.,2400.),
                "stroke-opacity"=>s.sa=number(v)?.clamp(0.,1.),
                "fill-opacity"=>s.fa=number(v)?.clamp(0.,1.),
                "opacity"=>opacity=number(v)?.clamp(0.,1.),
                "fill-rule"=>s.rule=if v=="evenodd"{Rule::Evenodd}else{Rule::Nonzero},
                "stroke-linecap"=>s.cap=match v{"round"=>Cap::Round,"square"=>Cap::Square,_=>Cap::Butt},
                "stroke-linejoin"=>s.join=match v{"round"=>Join::Round,"bevel"=>Join::Bevel,_=>Join::Miter},
                "transform"=>{
                    let t=v.parse::<svgtypes::Transform>().map_err(|_|INVALID_SVG)?;
                    s.transform=Affine([t.a,t.b,t.c,t.d,t.e,t.f]).then(self.transform);
                    if !s.transform.valid(){return Err(INVALID_SVG.into());}
                }
                _=>{}
            }
        }
        s.alpha*=opacity;
        Ok(Some(s))
    }
    fn add(&self,mut c:Curve,paths:&mut Paths,subpath:bool)->Result<()>{
        if c.nodes.len()<2{return Ok(());}
        c.filled=self.fill.is_some()&&c.nodes.len()>=3;
        c.stroked=self.line.is_some()&&self.width>0.;
        if c.closed&&c.nodes.len()==2&&self.fill.is_some(){c.filled=true;}
        if !c.filled&&!c.stroked{return Ok(());}
        if let Some((fill,_))=&self.fill{c.fill.clone_from(fill);}
        if let Some((color,_))=&self.line{c.color.clone_from(color);}
        let fa=self.fill.as_ref().map_or(0.,|v|v.1*self.fa);
        let sa=self.line.as_ref().map_or(0.,|v|v.1*self.sa);
        if c.filled&&c.stroked&&(fa-sa).abs()>1e-6{
            let mut fill=c.clone();fill.stroked=false;fill.opacity=self.alpha*fa;
            self.finish(fill,paths,subpath)?;c.filled=false;
        }
        c.opacity=self.alpha*if c.filled{fa}else{sa};
        self.finish(c,paths,subpath)
    }
    fn finish(&self,mut c:Curve,paths:&mut Paths,subpath:bool)->Result<()>{
        c.width=self.width.max(0.1);c.style.rule=self.rule;c.style.cap=self.cap;c.style.join=self.join;
        c.id=format!("svg-{}",paths.items.len());
        if subpath&&c.filled{
            let winding=|v:&Curve|v.segments().map(|s|s.0[0].cross(s.0[3])).sum::<f64>();
            c.style.op=Some(if self.rule==Rule::Evenodd{Op::Xor}
                else if paths.items.last().is_some_and(|last|winding(last)*winding(&c)*self.transform.det()<0.){Op::Subtract}
                else{Op::Add});
        }
        c.transform(self.transform,true)?;
        paths.push(c)?;Ok(())
    }
}
fn path(d:&str,style:&StyleState,paths:&mut Paths)->Result<()>{
    let mut c=Curve::new("part");
    let mut subpath=false;
    for (n,entry) in SimplifyingPathParser::from(d).enumerate(){
        if n>MAX_NODES*2||c.nodes.len()>MAX_NODES{return Err(RANGE.into());}
        match entry.map_err(|_|INVALID_SVG)?{
            Cmd::MoveTo{x,y}=>{
                if c.nodes.len()>=2{style.add(c,paths,subpath)?;subpath=true;}
                c=Curve::new("part");c.nodes.push(Node::at(Point::new(x,y)));
            }
            Cmd::LineTo{x,y}=>c.nodes.push(Node::at(Point::new(x,y))),
            Cmd::Quadratic{x1,y1,x,y}=>{
                let prev=c.nodes.last_mut().ok_or(INVALID_SVG)?;
                let joint=Point::new(x1,y1);
                prev.exit=prev.at.lerp(joint,2./3.);
                let mut next=Node::at(Point::new(x,y));
                next.enter=next.at.lerp(joint,2./3.);c.nodes.push(next);
            }
            Cmd::CurveTo{x1,y1,x2,y2,x,y}=>{
                c.nodes.last_mut().ok_or(INVALID_SVG)?.exit=Point::new(x1,y1);
                let mut next=Node::at(Point::new(x,y));next.enter=Point::new(x2,y2);
                c.nodes.push(next);
            }
            Cmd::ClosePath=>{
                c.closed=true;
                if c.nodes.len()>2&&c.nodes[0].at==c.nodes.last().unwrap().at{
                    c.nodes[0].enter=c.nodes.pop().unwrap().enter;
                }
            }
        }
    }
    style.add(c,paths,subpath)
}
fn visit(node:Xml<'_,'_>,parent:&StyleState,paths:&mut Paths,depth:u8)->Result<()>{
    if depth>48{return Err(INVALID_SVG.into());}
    let Some(s)=parent.local(node)?else{return Ok(());};
    let get=|k:&str|number(node.attribute(k).unwrap_or("0"));
    let tag=node.tag_name().name();
    match tag{
        "svg"|"g"=>{
            for child in node.children().filter(|n|n.is_element()){visit(child,&s,paths,depth+1)?;}
        }
        "desc"|"title"|"metadata"=>{}
        "path"=>path(node.attribute("d").ok_or(INVALID_SVG)?,&s,paths)?,
        "rect"=>{
            let a=Point::new(get("x")?,get("y")?);let size=Point::new(get("width")?,get("height")?);
            if size.x<=0.||size.y<=0.{return Err(INVALID_SVG.into());}
            let mut rect=Primitive::new(Kind::Rect,a,a+size);
            rect.corners=[get("rx")?.max(get("ry")?);4];
            s.add(rect.build("rect")?,paths,false)?;
        }
        "circle"|"ellipse"=>{
            let center=Point::new(get("cx")?,get("cy")?);
            let r=if tag=="circle"{Point::new(get("r")?,get("r")?)}else{Point::new(get("rx")?,get("ry")?)};
            if r.x<=0.||r.y<=0.{return Err(INVALID_SVG.into());}
            let c=Primitive::new(Kind::Ellipse,center-r,center+r).build("oval")?;
            s.add(c,paths,false)?;
        }
        "line"=>{
            let a=Point::new(get("x1")?,get("y1")?);let b=Point::new(get("x2")?,get("y2")?);
            s.add(Curve::polyline("line",[a,b],false),paths,false)?;
        }
        "polygon"|"polyline"=>{
            let values=node.attribute("points").ok_or(INVALID_SVG)?;
            let mut d=String::from("M");d.push_str(values);
            if tag=="polygon"{d.push('z');}
            path(&d,&s,paths)?;
        }
        _=>return Err(EXTERNAL.into()),
    }
    Ok(())
}
pub(super) fn read(name:&str,bytes:&[u8])->Result<Preset>{
    if bytes.len()>LIMIT{return Err("SVG 文件超过 4 MiB".into());}
    let text=std::str::from_utf8(bytes).map_err(|_|INVALID_SVG)?;
    let options=ParsingOptions{allow_dtd:false,nodes_limit:16384};
    let tree=roxmltree::Document::parse_with_options(text,options).map_err(|_|INVALID_SVG)?;
    let root=tree.root_element();
    if root.tag_name().name()!="svg"{return Err(INVALID_SVG.into());}
    let mut paths=Paths::default();
    visit(root,&StyleState::default(),&mut paths,0)?;
    Preset::define(name,MINE,&paths,true)
}
pub(super) fn write(p:&Preset)->Result<Vec<u8>>{
    let mut out=format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}">"#,p.width,p.height);
    let geometry;
    let paths=if p.vector.items.iter().any(|c|matches!(c.style.op,Some(Op::Xor|Op::Subtract|Op::Intersect))){
        let ctx=Context::standalone();
        geometry=merge(std::slice::from_ref(&p.vector),Op::Add,0.08,Work::new(&ctx,32<<20))?;
        &geometry
    }else{&p.vector};
    let compound=paths.items.iter().any(|c|c.style.op==Some(Op::Xor));
    for (i,c) in paths.items.iter().enumerate(){
        if c.style.ink!=Fill::Solid||c.style.arrow.is_some()||c.style.dash!=Dash::Solid{
            return Err("此形状含图案、箭头或虚线，请导出原生形状库以保留样式".into());
        }
        if !compound||i==0{
            let fill=if c.filled{&c.fill}else{"none"};let stroke=if c.stroked{&c.color}else{"none"};
            let join=match c.style.join{Join::Miter=>"miter",Join::Round=>"round",Join::Bevel=>"bevel"};
            let cap=match c.style.cap{Cap::Butt=>"butt",Cap::Round=>"round",Cap::Square=>"square"};
            write!(&mut out,r#"<path fill="{fill}" stroke="{stroke}" stroke-width="{}" opacity="{}" fill-rule="evenodd" stroke-linejoin="{join}" stroke-linecap="{cap}" d=""#,c.width,c.opacity).unwrap();
        }
        let a=c.nodes[0].at;
        write!(&mut out,"M{} {}",a.x,a.y).unwrap();
        for s in c.segments(){
            let [_,b,c,d]=s.0;
            write!(&mut out,"C{} {} {} {} {} {}",b.x,b.y,c.x,c.y,d.x,d.y).unwrap();
        }
        if c.closed{out.push('Z');}
        if !compound||i+1==paths.items.len(){out.push_str("\"/>");}
    }
    out.push_str("</svg>");
    if out.len()>LIMIT{return Err(FULL_LIBRARY.into());}Ok(out.into_bytes())
}
