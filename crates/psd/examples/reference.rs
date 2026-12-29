//! Independent checker fixtures. This example does not accept user artwork.
use std::{fs,io::BufWriter};
use mousedraw_canvas::{Depth,Document,Layer,Tiles};
use mousedraw_psd::{CHANNELS_KEY,Format,Mode,read,write};
use mousedraw_workset::Context;
fn appearance_fixture(ctx:&Context)->Result<Document,String>{
    use mousedraw_fill as fill;
    use mousedraw_style::{Kind,Style,Band,Gate,Pattern};
    let mut w=fill::Work::new(ctx,48<<20);
    let mut d=Document::new(14,8,Depth::Sixteen)?;
    d.paper=None;
    let mut solid=Layer::empty(1,"Solid");
    let color=fill::Spec::solid([167,3030,62201]);
    solid.pixels=fill::draw(d.dimensions(),d.depth,&color,None,&mut w)?;
    fill::save(&mut solid,&color)?;
    let mut stripe=Layer::empty(2,"Gradient");
    let mut ramp=fill::Ramp::pair([10,55878,201],[501,2487,90]);
    ramp.opacity[1].opacity=0.3125;
    ramp.colors[0].stop.mid=0.78;
    let mut gradient=fill::Spec::new(d.dimensions(),ramp);
    gradient.kind=fill::Kind::Reflected;
    gradient.reverse=true;
    gradient.set_line([7.,4.].into(),[10.,4.].into(),Some(1.));
    stripe.pixels=fill::draw(d.dimensions(),d.depth,&gradient,None,&mut w)?;
    fill::save(&mut stripe,&gradient)?;
    let mut printed=Layer::empty(3,"Pattern");
    let colors=[[1,300,5002,0],[417,4,5085,5555],[61234,738,104,65535]];
    let mut texels=Tiles::default();
    texels.row_mut(0,0,3).copy_from_slice(&colors);
    let mut spec=fill::Spec::swatch(fill::Swatch::new("Stamp".into(),[3,1]));
    spec.translate(2.,1.);
    spec.scale_angle(6.,45.);
    fill::embed(&mut d,&mut spec,&texels,&mut w)?;
    printed.pixels=fill::draw(d.dimensions(),d.depth,&spec,Some(&texels),&mut w)?;
    fill::save(&mut printed,&spec)?;
    let mut appearance=Style{angle:51.,altitude:34.,channels:[true,false,true],..Style::default()};
    appearance.blend_if.insert(Band::Blue,Gate{source:[3,24,166,195],under:[9,77,177,255]});
    for kind in [Kind::Stroke,Kind::DropShadow,Kind::DropShadow,Kind::PatternOverlay]{
        appearance.add(kind)?;
    }
    appearance.items[0].pattern=Pattern::Custom;
    appearance.items[0].swatch=Some(std::sync::Arc::new(mousedraw_style::Swatch::new(3,1,&colors)?));
    appearance.items[1].set_color(false,[982,499,119]);
    appearance.items[1].distance=8.25;
    appearance.items[2].enabled=false;
    appearance.items[3].size=3.5;
    d.layers=vec![solid,stripe,printed];
    d.active=3;
    use mousedraw_canvas::history::comps::{Book,Flags};
    let mut book=Book::default();
    book.add(&mut d,"Flat","",Flags::ALL)?;
    mousedraw_canvas::style::write(d.active_mut(),&appearance)?;
    book.add(&mut d,"Shadow","",Flags::ALL)?;
    book.save(&mut d)?;
    Ok(d)
}
fn library_fixture(ctx:&Context)->Result<(),String>{
    use std::io::Write;
    use mousedraw_fill as fill;
    use mousedraw_psd::{asl::{self,Entry,Part},pat,grd};
    let save=|name:&str,data:Vec<u8>|->Result<(),String>{
        let mut file=fs::File::options().write(true).create_new(true).open(name).map_err(|e|e.to_string())?;
        file.write_all(&data).map_err(|e|e.to_string())?;
        println!("written {name}");
        Ok(())
    };
    let d=appearance_fixture(ctx)?;
    let mut w=fill::Work::new(ctx,48<<20);
    let gradient=fill::open(&d.layers[1])?;
    save("synthetic-library.grd",grd::encode(&[gradient.ramp])?)?;
    let shape=fill::open(d.active_layer())?;
    let pixels=fill::pattern_tile(&d,&shape,&mut w)?.ok_or("missing synthetic pattern")?;
    let swatch=fill::Swatch::new("Stamp".into(),[3,1]);
    save("synthetic-library.pat",pat::encode(&[(swatch,pixels)],&mut w)?)?;
    let style=mousedraw_canvas::style::read(d.active_layer())?.ok_or("missing synthetic style")?;
    let entries=[Part::Full,Part::Blend,Part::Effects].map(|part|{
        (Entry{name:format!("样式 {part:?}"),id:String::new(),style:style.clone(),
            opacity:21845,fill:43690,blend:mousedraw_canvas::Blend::Multiply},part)
    });
    save("synthetic-library.asl",asl::encode_parts(&entries,48<<20,ctx)?)
}
fn main()->Result<(),String>{
    let ctx=Context::standalone();
    library_fixture(&ctx)?;
    let io=|e:std::io::Error|e.to_string();
    let mut doc=Document::new(17,9,Depth::Sixteen)?;
    doc.paper=None;
    let mut base=Layer::empty(9,"蓝色 / 光");
    let mut mask=Tiles::default();
    let mut extra=Tiles::default();
    for y in 0..doc.height{
        for x in 0..doc.width{
            let n=(x+y*doc.width) as u16;
            base.pixels.row_mut(x,y,doc.width)[0]=[n*371,1+n,65535-n,n*19];
            mask.row_mut(x,y,doc.width)[0][3]=65535-n*11;
            extra.row_mut(x,y,doc.width)[0][3]=n*191;
        }
    }
    base.mask=Some(mask);
    let mut folder=Layer::empty(18,"文件夹");
    folder.group=true;folder.passthrough=true;
    let mut child=Layer::empty(23,"透明画层");
    child.parent=Some(18);
    doc.layers=vec![base,child,folder];
    doc.active=9;
    doc.planes.insert("spot".into(),extra);
    doc.metadata.insert("mds1.root".into(),serde_json::json!({"extra":{
        "guides":{"items":[
            {"id":"vertical","axis":"x","at":3.125,"color":"#07113b"},
            {"id":"horizontal","axis":"y","at":5.5,"color":"#ff197a"}
        ],"grid":{"x":48.0,"y":80.0,"divisions":4}},
        "slices":{"items":[
            {"id":"native-web","name":"图标","x":2,"y":1,"w":9,"h":5,"layer":"rust-9",
                "format":"webp","alt":"示例","url":"#icon","background":"#831cc9"},
            {"id":"native-no-image","name":"说明","x":11,"y":1,"w":4,"h":5,
                "format":"none","text":"图注"}
        ]}
    }}).to_string().into());
    doc.metadata.insert(CHANNELS_KEY.into(),r##"[{"plane":"spot","name":"保护轮廓","display":"spot","color":"#2072d1","opacity":0.48,"psdId":28}]"##.into());
    use mousedraw_canvas::history::comps::{Book,Flags,Point as Origin,set_origins};
    doc.active_mut().metadata.insert("mds1.row".into(),r#"{"id":"rust-9"}"#.into());
    let mut comps=Book::default();
    doc.active_mut().visible=false;
    doc.active_mut().blend=mousedraw_canvas::Blend::Multiply;
    doc.active_mut().opacity=21845;
    set_origins(doc.active_mut(),[Origin{x:-12.,y:7.};2])?;
    comps.add(&mut doc,"夜间","第一方案",Flags::ALL)?;
    doc.active_mut().visible=true;
    doc.active_mut().blend=mousedraw_canvas::Blend::Normal;
    doc.active_mut().opacity=65535;
    set_origins(doc.active_mut(),[Origin::default();2])?;
    comps.add(&mut doc,"日间","第二方案",Flags::ALL)?;
    comps.save(&mut doc)?;
    for (ext,format) in [("psd",Format::Psd),("psb",Format::Psb)]{
        let path=format!("synthetic-rgba16.{ext}");
        let f=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        write(BufWriter::new(f),&doc,format,32<<20,&ctx)?;
        let check=read(fs::File::open(&path).map_err(io)?,Mode::Layers,32<<20,&ctx)?;
        assert_eq!(check.doc.layers.len(),3);
        assert_eq!(Book::load(&check.doc)?.items.len(),2);
        assert_eq!(mousedraw_guides::State::load(&check.doc)?.guides.items.len(),2);
        let menu:serde_json::Value=serde_json::from_str(&check.doc.metadata["mds1.root"]).map_err(|e|e.to_string())?;
        assert_eq!(menu["extra"]["slices"]["items"][0]["format"],"webp");
        assert_eq!(check.doc.active_layer().pixels.pixel(16,8),doc.active_layer().pixels.pixel(16,8));
        println!("written {path}");
    }
    let mut other=Document::new(64,32,Depth::Sixteen)?;
    other.paper=None;
    other.active_mut().name="mask".into();
    let mut mask=Tiles::default();
    for y in 0..32{
        other.active_mut().pixels.row_mut(0,y,64).fill([101,202,303,65535]);
        mask.row_mut(0,y,64).fill([0,0,0,40003]);
    }
    other.active_mut().mask=Some(mask);
    other.active_mut().mask_default=0;
    use mousedraw_paths::{Curve,Point,Mask,Paths,Work,set_mask};
    let mut m=Mask::new(Paths::single(Curve::polyline("box",[
        Point::new(8.,4.),Point::new(56.,4.),Point::new(56.,28.),Point::new(8.,28.),
    ],true)));
    m.linked=false;
    set_mask(&mut other,1,Some(&m),Work::new(&ctx,32<<20))?;
    use mousedraw_typography as ty;
    let mut t=ty::Spec{value:"Test 文".into(),x:6.5,y:4.,..Default::default()};
    t.character.size=12.;
    t.character.font="ArialMT".into();
    t.runs.push(ty::Run{start:0,end:4,style:ty::CharacterPatch{weight:Some(true),..Default::default()}});
    let mut title=Layer::empty(2,"label");
    title.metadata.insert(ty::TEXT.to_owned(),serde_json::to_string(&t).map_err(|e|e.to_string())?.into());
    title.pixels.row_mut(7,4,64)[0]=[65535;4];
    other.layers.push(title);
    let mut source=Document::new(8,5,Depth::Sixteen)?;
    source.paper=None;
    source.active_mut().name="原稿".into();
    source.active_mut().pixels.row_mut(2,0,8)[0]=[12345,2,3,65535];
    source.layers.push(Layer::empty(6,"底稿"));
    let payload=mousedraw_mds::encode_embedded(&source,8<<20,&ctx)?;
    use sha2::{Digest,Sha256};
    let sha=format!("{:x}",Sha256::digest(&payload));
    let id="7516d94fec7f48a6a1e8940dc537fef3";
    let mut objects=Document::new(40,16,Depth::Sixteen)?;
    objects.paper=None;
    objects.assets.insert(format!("mousedraw.smart.source.{id}"),payload.into());
    objects.layers.push(Layer::empty(2,"副本"));
    for (layer,x) in objects.layers.iter_mut().zip([3u32,20]){
        let matrix=[1.,0.,x as f64,0.,1.,0.,0.,0.,1.];
        layer.metadata.insert(mousedraw_canvas::effect::SMART.into(),serde_json::json!({
            "name":"对照","format":"mds","digest":sha,"levels":1,
            "id":id,"matrix":matrix,"reset":matrix,"linked":false,"dimensions":[8,5]
        }).to_string().into());
        layer.pixels.row_mut(x+2,0,40)[0]=[12345,2,3,65535];
    }
    let mut adjustments=Document::new(8,6,Depth::Sixteen)?;
    adjustments.paper=None;
    adjustments.active_mut().pixels.row_mut(0,0,8).fill([171,54321,3389,65535]);
    for cmd in 78..=95u16{
        let mut a=mousedraw_tone::Adjustment::new(cmd,[30,55,125],[210,155,241])?;
        match cmd{
            78=>a.values[1]=1.15,
            79=>a.curves[1].insert(1,mousedraw_tone::Knot{input:257*80,output:257*100}),
            80=>a.values=vec![-19.,12.,4.],
            84=>a.values=vec![21.,-32.],
            85=>a.values[0]=0.75,
            86=>a.values[0]=-50.,
            89=>a.cube=Some(std::sync::Arc::new(mousedraw_tone::Cube{
                name:"双色".into(),size:2,pixels:(0..8).map(|i|[0,i*7500,9]).collect()
            })),
            91=>a.values[0]=224.5,
            92=>a.reverse=true,
            _=>{}
        }
        let mut l=Layer::empty(u64::from(cmd),format!("A{cmd}"));
        mousedraw_canvas::effect::set_adjustment(&mut l,&a)?;
        adjustments.layers.push(l);
    }
    use mousedraw_filters::{Job,Step,Stack,Op,definition,render};
    let mut filters=Document::new(11,7,Depth::Sixteen)?;
    filters.paper=None;
    filters.active_mut().pixels.row_mut(2,3,11)[0]=[101,333,59987,65535];
    let iter=[18,3,11].into_iter().map(|n|{
        let mut r=definition(n).unwrap().defaults([0;3],[255;3]);
        if n==18{r.values[0]=2.75;}
        let mut step=Step::new(Op::Filter(r),None);
        if n==11{step.enabled=false;step.opacity=21845;step.blend=mousedraw_canvas::Blend::Multiply;}
        step
    });
    let stack=Stack{base:filters.active_layer().pixels.clone(),steps:iter.collect(),editing:false};
    let job=Job::stack(&filters,&stack);
    render(&filters,&job,48<<20,&ctx)?.apply(&mut filters)?;
    let mut shapes=Document::new(64,32,Depth::Sixteen)?;
    shapes.paper=None;
    let mut shape=Curve::polyline("test",[Point::new(8.,4.),Point::new(56.,4.),Point::new(51.,28.),Point::new(8.,28.)],true);
    shape.nodes[1].exit=Point::new(62.,16.);
    shape.fill="#1177cc".into();
    shape.color="#ff6633".into();
    shape.stroked=true;
    shape.width=3.25;
    shape.style.join=mousedraw_paths::Join::Round;
    let vector=Paths::single(shape);
    let pixels=mousedraw_paths::project(&vector,shapes.dimensions(),Work::new(&ctx,16<<20))?;
    shapes.active_mut().pixels=pixels;
    mousedraw_paths::put_layer_vector(shapes.active_mut(),Some(&vector))?;
    let mut names=mousedraw_paths::Book::default();
    names.add("前景",vector.clone())?;
    let outline=Paths::single(Curve::polyline("line",[Point::new(1.,2.),Point::new(9.,17.)],false));
    let mut rect=mousedraw_paths::Primitive::new(mousedraw_paths::Kind::Rect,Point::new(16.,8.),Point::new(48.,24.));
    rect.corners=[1.5,2.,4.,3.];
    let mut round=rect.build("live")?;
    round.opacity=0.375;
    round.style.ink=mousedraw_paths::Fill::Linear;
    round.style.angle=13.25;
    round.fill="#00bb11".into();
    round.style.second="#aa0022".into();
    let live=Paths::single(round);
    let mut panel=Layer::empty(2,"Rounded");
    panel.pixels=mousedraw_paths::project(&live,shapes.dimensions(),Work::new(&ctx,16<<20))?;
    mousedraw_paths::put_layer_vector(&mut panel,Some(&live))?;
    shapes.layers.push(panel);
    let clip_id=names.add("背景",live)?;
    names.clip=Some(mousedraw_paths::Clip{id:clip_id,flatness:0.625,rest:Default::default()});
    mousedraw_paths::set_book(&mut shapes,&names)?;
    mousedraw_paths::set_work(&mut shapes,Some(&outline))?;
    for (ext,format) in [("psd",Format::Psd),("psb",Format::Psb)]{
        let path=format!("synthetic-shape.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        let warnings=write(BufWriter::new(file),&shapes,format,32<<20,&ctx)?;
        assert!(warnings.is_empty(),"{warnings:?}");
        println!("written {path}");
        let path=format!("synthetic-vector.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        write(BufWriter::new(file),&other,format,32<<20,&ctx)?;
        println!("written {path}");
        let path=format!("synthetic-placed.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        let notes=write(BufWriter::new(file),&objects,format,32<<20,&ctx)?;
        assert!(notes.is_empty(),"{notes:?}");
        println!("written {path}");
        let path=format!("synthetic-adjustments.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        write(BufWriter::new(file),&adjustments,format,48<<20,&ctx)?;
        println!("written {path}");
        let path=format!("synthetic-filters.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        write(BufWriter::new(file),&filters,format,48<<20,&ctx)?;
        println!("written {path}");
        let path=format!("synthetic-appearance.{ext}");
        let file=fs::File::options().write(true).create_new(true).open(&path).map_err(io)?;
        let warnings=write(BufWriter::new(file),&appearance_fixture(&ctx)?,format,48<<20,&ctx)?;
        assert!(warnings.is_empty(),"{warnings:?}");
        println!("written {path}");
    }
    Ok(())
}
