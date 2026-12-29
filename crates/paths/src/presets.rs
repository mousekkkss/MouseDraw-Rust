//! Local shape libraries. Portable files contain geometry and visible
//! styles only, with no brush registries, layer extensions or external URLs.
use super::*;
mod csh;
mod svg;
pub const FILE_LIMIT:usize=32<<20;
const NODE_LIMIT:usize=95_000;
const ITEM_LIMIT:usize=4096;
const BAD:&str="形状预设的格式或尺寸无效";
const FULL_LIBRARY:&str="形状数量或节点总数过多，请分组处理";
pub const MINE:&str="我的形状";

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Preset{
    pub id:String,pub name:String,pub folder:String,pub width:f64,pub height:f64,pub vector:Paths,
    #[serde(default)]
    pub colored:bool,
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Library{
    pub rows:Vec<Preset>,pub folders:Vec<String>,pub favorites:Vec<String>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Format{Svg,Csh,Json}
impl Format{
    pub fn extension(self)->&'static str{match self{Self::Svg=>"svg",Self::Csh=>"csh",Self::Json=>"mdshape"}}
}
fn label(s:&str,fallback:&str)->String{
    let s:String=s.trim().chars().filter(|c|!c.is_control()).take(78).collect();
    if s.is_empty(){fallback.into()}else{s}
}
fn valid_text(s:&str)->bool{!s.trim().is_empty()&&s.chars().count()<=120&&!s.chars().any(char::is_control)}
impl Preset{
    pub fn define(name:&str,folder:&str,src:&Paths,colored:bool)->Result<Self>{
        src.validate()?;
        let b=src.bounds().ok_or(BAD)?;
        let mut value=Self{id:"user".into(),name:label(name,"自定形状"),folder:label(folder,MINE),
            width:b.size().x.max(1.),height:b.size().y.max(1.),vector:src.clone(),colored};
        value.clean();
        for c in &mut value.vector.items{
            c.transform(Affine::translate(b.min*(-1.)),false)?;
        }
        value.check()?;
        Ok(value)
    }
    fn clean(&mut self){
        self.vector.rest.clear();
        self.vector.ink=false;
        for c in &mut self.vector.items{
            c.shape=None;c.rest.clear();c.style.rest.clear();
            if !self.colored{
                c.filled=c.closed;c.stroked=!c.closed;c.opacity=1.;c.width=1.;
                c.fill="#000000".into();c.color="#000000".into();
                c.style=Style{op:c.style.op,rule:c.style.rule,..Default::default()};
            }
        }
    }
    fn check(&self)->Result<usize>{
        if !valid_id(&self.id)||!valid_text(&self.name)||!valid_text(&self.folder)||
            !(1e-6..=1e7).contains(&self.width)||!(1e-6..=1e7).contains(&self.height){return Err(BAD.into());}
        self.vector.validate()?;
        if self.vector.ink{return Err(BAD.into());}
        Ok(self.vector.items.iter().map(|c|c.nodes.len()).sum())
    }
    pub fn instance(&self,a:Point,b:Point,keep:bool)->Result<Paths>{
        self.check()?;
        let mut value=self.clone();
        value.colored&=keep;
        value.clean();
        let mut g=Primitive::new(Kind::CustomShape,a,b);
        if !g.valid(){return Err(BAD.into());}
        let matrix=Affine::scale(g.w/value.width,g.h/value.height).then(g.matrix);
        g.rest.insert("title".into(),json!(value.name));
        g.rest.insert("bundle".into(),json!(value.id));
        g.rest.insert("preserve".into(),json!(value.colored));
        for c in &mut value.vector.items{
            c.transform(matrix,value.colored)?;
            c.shape=Some(g.clone());
        }
        Ok(value.vector)
    }
}
impl Library{
    pub fn validate(&self)->Result<()>{
        if self.rows.len()>ITEM_LIMIT||self.folders.len()>ITEM_LIMIT||self.favorites.len()>ITEM_LIMIT{return Err(FULL_LIBRARY.into());}
        let mut ids=BTreeSet::new();let mut total=0;
        for row in &self.rows{
            total+=row.check()?;
            if !ids.insert(&row.id)||total>NODE_LIMIT{return Err(FULL_LIBRARY.into());}
        }
        if self.folders.iter().any(|s|!valid_text(s))||self.favorites.iter().any(|id|!valid_id(id)){return Err(BAD.into());}
        Ok(())
    }
    pub fn extend(&mut self,mut rows:Vec<Preset>)->Result<()>{
        if self.rows.len()+rows.len()>ITEM_LIMIT{return Err(FULL_LIBRARY.into());}
        let mut used:BTreeSet<_>=self.rows.iter().map(|r|r.id.clone()).collect();
        let mut folders:BTreeSet<_>=self.folders.iter().cloned().collect();
        let mut nodes=self.rows.iter().flat_map(|r|&r.vector.items).map(|c|c.nodes.len()).sum::<usize>();
        let mut n=1;
        for row in &mut rows{
            row.clean();
            while used.contains(&row.id)||row.id.starts_with("builtin-"){
                row.id=format!("shape-{n}");n+=1;
            }
            nodes+=row.check()?;
            if nodes>NODE_LIMIT{return Err(FULL_LIBRARY.into());}
            used.insert(row.id.clone());folders.insert(row.folder.clone());
        }
        if folders.len()>ITEM_LIMIT{return Err(FULL_LIBRARY.into());}
        self.folders=folders.into_iter().collect();
        self.rows.extend(rows);Ok(())
    }
    pub fn encode(&self)->Result<Vec<u8>>{
        self.validate()?;
        let mut source=self.clone();
        for r in &mut source.rows{r.clean();}
        let data=serde_json::to_vec(&source).map_err(|_|BAD)?;
        if data.len()>FILE_LIMIT{return Err(FULL_LIBRARY.into());}
        Ok(data)
    }
    pub fn decode(bytes:&[u8])->Result<Self>{
        if bytes.is_empty()||bytes.len()>FILE_LIMIT{return Err(FULL_LIBRARY.into());}
        let mut data:Self=serde_json::from_slice(bytes).map_err(|_|BAD)?;
        for row in &mut data.rows{row.clean();}
        data.validate()?;Ok(data)
    }
}

pub fn import(name:&str,bytes:&[u8])->Result<Vec<Preset>>{
    if bytes.len()>FILE_LIMIT||bytes.is_empty(){return Err(BAD.into());}
    let (stem,ext)=name.rsplit_once('.').unwrap_or((name,""));
    match ext.to_ascii_lowercase().as_str(){
        "csh"=>csh::read(bytes),
        "svg"=>svg::read(stem,bytes).map(|p|vec![p]),
        "mdshape"|"json"=>Library::decode(bytes).map(|d|d.rows),
        _=>Err("请选择 SVG、CSH 或 MouseDraw 形状库".into()),
    }
}
pub fn export(rows:&[Preset],format:Format)->Result<Vec<u8>>{
    if rows.is_empty()||rows.len()>ITEM_LIMIT{return Err(BAD.into());}
    let mut total=0;
    for row in rows{total+=row.check()?;if total>NODE_LIMIT{return Err(FULL_LIBRARY.into());}}
    match format{
        Format::Csh=>csh::write(rows),
        Format::Svg if rows.len()==1=>svg::write(&rows[0]),
        Format::Svg=>Err("每次只能导出一个 SVG 图形".into()),
        Format::Json=>Library{rows:rows.to_vec(),..Default::default()}.encode(),
    }
}

/// A small, generated set of primitives keeps the picker useful offline.
pub fn builtins()->Vec<Preset>{
    let mut rows=Vec::new();
    let mut add=|name:&str,group:&str,c:Curve|{
        if let Ok(mut p)=Preset::define(name,group,&Paths::single(c),false){
            p.id=format!("builtin-{}",rows.len());rows.push(p);
        }
    };
    for (name,sides,inset,round) in [
        ("五角星",5,39.,0.),("光芒",16,70.,0.),("圆角星",5,55.,6.),
        ("三角形",3,100.,0.),("六边形",6,100.,0.),("菱形",4,100.,0.),
        ("徽章",12,84.,3.),("四角星",4,24.,0.),("齿轮",10,78.,4.)
    ]{
        let g=Primitive{kind:Kind::Star,w:100.,h:100.,sides,inset,radius:round,..Default::default()};
        if let Ok(c)=g.build("form"){add(name,"几何",c);}
    }
    let poly=|pts:&[[f64;2]]|Curve::polyline("sign",pts.iter().copied().map(Point::from),true);
    add("前进","符号",poly(&[[0.,32.],[55.,32.],[55.,0.],[100.,50.],[55.,100.],[55.,68.],[0.,68.]]));
    add("闪电","符号",poly(&[[45.,0.],[86.,0.],[57.,43.],[88.,43.],[12.,108.],[33.,59.],[6.,59.]]));
    add("十字","符号",poly(&[[0.,34.],[34.,34.],[34.,0.],[66.,0.],[66.,34.],[100.,34.],[100.,66.],[66.,66.],[66.,100.],[34.,100.],[34.,66.],[0.,66.]]));
    let mut heart=poly(&[[50.,97.],[50.,16.]]);
    heart.nodes[0].exit=Point::new(-49.,26.);heart.nodes[1].enter=Point::new(20.,-24.);
    heart.nodes[1].exit=Point::new(80.,-24.);heart.nodes[0].enter=Point::new(149.,26.);
    add("爱心","符号",heart);
    rows
}
