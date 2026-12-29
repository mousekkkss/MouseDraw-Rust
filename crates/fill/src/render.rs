use super::*;
enum Field{Solid(Color),Ramp(Box<table::Field>),Texture(pattern::TileField)}
/// A sampling plan per worker. Never rebuild colour tables inside a
/// destination tile loop. The footprint is in document pixels.
pub struct Source{field:Field,depth:Depth,footprint:f64}
impl Source{
    pub fn new(spec:&Spec,pattern:Option<&Tiles>,depth:Depth,footprint:f64,w:&mut Work<'_>)->Result<Self>{
        if !footprint.is_finite()||footprint<=0.{return Err("填充缩放比例无效".into());}
        spec.basis()?;
        let field=match &spec.fill{
            Some(Material::Solid{color,rgb16})=>{
                let [r,g,b]=words(color,*rgb16)?;
                Field::Solid(quantize([r,g,b,FULL],depth))
            }
            Some(Material::Pattern(fill))=>Field::Texture(pattern::TileField::new(spec,fill,pattern.ok_or("请选择图案")?,footprint,w)?),
            None=>Field::Ramp(Box::new(table::Field::new(spec,w)?)),
        };
        Ok(Self{field,depth,footprint})
    }
    #[inline]
    pub fn sample(&self,p:Point)->Color{
        let value=match &self.field{
            Field::Solid(v)=>*v,
            Field::Ramp(field)=>field.sample(p,self.depth,self.footprint),
            Field::Texture(field)=>field.sample(p),
        };
        quantize(value,self.depth)
    }
    #[inline]
    pub fn pixel(&self,x:u32,y:u32)->Color{self.sample(Point{x:x as f64+0.5,y:y as f64+0.5})}
}
fn check_size([w,h]:Coord)->Result<()>{
    if w==0||h==0||w.max(h)>131072{return Err("画面尺寸无效".into());}
    Ok(())
}
pub fn draw(size:Coord,depth:Depth,spec:&Spec,pattern:Option<&Tiles>,w:&mut Work<'_>)->Result<Tiles>{
    check_size(size)?;
    let source=Source::new(spec,pattern,depth,1.,w)?;
    let mut out=Tiles::default();
    let mut shared=std::collections::BTreeMap::new();
    let map=spec.basis()?;
    let (repeat_x,repeat_y)=match &source.field{
        Field::Solid(_)=>(true,true),
        Field::Ramp(_) if spec.perspective.is_none()&&(spec.kind==Kind::Linear||spec.kind==Kind::Reflected)=>(map.du[0]==0.,map.du[1]==0.),
        _=>(false,false),
    };
    for ty in 0..size[1].div_ceil(EDGE){
        for tx in 0..size[0].div_ceil(EDGE){
            w.reserve(96)?;
            let x=tx*EDGE;let y=ty*EDGE;
            let width=EDGE.min(size[0]-x);let height=EDGE.min(size[1]-y);
            let cache_key=(if repeat_x{0}else{x},if repeat_y{0}else{y},width,height);
            if (repeat_x||repeat_y)&&let Some(prior)=shared.get(&cache_key){
                out.set([tx,ty],Option::<Arc<Tile>>::clone(prior));continue;
            }
            w.reserve(PIXELS*8)?;
            let mut data=vec![CLEAR;PIXELS];
            let mut used=false;
            for j in 0..height{
                let start=j as usize*SIDE;
                let row=&mut data[start..start+width as usize];
                if let Field::Solid(c)=&source.field{
                    row.fill(*c);used=true;
                }else{
                    for (i,c) in row.iter_mut().enumerate(){
                        *c=source.pixel(x+i as u32,y+j);
                        used|=*c!=CLEAR;
                    }
                }
            }
            let page=if used{Tile::from_pixels(data).map(Arc::new)}else{None};
            if repeat_x||repeat_y{shared.insert(cache_key,page.clone());}
            if page.is_some(){out.set([tx,ty],page);}
        }
    }
    Ok(out)
}
/// A packed preview for image widgets. Coordinates always refer to the
/// original-size document, so a fit-to-view pass cannot modify a recipe.
pub fn preview(size:Coord,target:Coord,depth:Depth,spec:&Spec,pattern:Option<&Tiles>,w:&mut Work<'_>)->Result<Vec<Color>>{
    check_size(size)?;check_size(target)?;
    let sx=size[0]as f64/target[0]as f64;
    let sy=size[1]as f64/target[1]as f64;
    let area=target[0]as usize*target[1]as usize;
    w.reserve(area*8)?;
    let source=Source::new(spec,pattern,depth,sx.max(sy),w)?;
    let mut data=Vec::with_capacity(area);
    for y in 0..target[1]{
        w.checkpoint()?;
        for x in 0..target[0]{
            data.push(source.sample(Point{x:(x as f64+0.5)*sx,y:(y as f64+0.5)*sy}));
        }
    }
    Ok(data)
}
