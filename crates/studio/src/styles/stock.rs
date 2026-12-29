//! Small procedural samples. No asset, font or brush file is required.
use super::*;
pub(super) fn samples()->Vec<Preset>{
    use fx::{Kind::*,Side,Contour,Pattern};
    let step=|kind,color:&str,weight:f64,size:f64|{
        let mut p=Step::new(kind);p.color=color.into();p.size=size;p.opacity=weight;p
    };
    let mut rows=vec![];
    let mut add=|name:&str,fill:u16,mut steps:Vec<Step>|{
        for (n,p)in steps.iter_mut().enumerate(){p.id=format!("effect_{}",n+1)}
        let draft=Draft{fill,style:Style{items:steps,..Default::default()},..Default::default()};
        rows.push(Preset{name:name.into(),id:format!("built.{}",rows.len()),folder:BUILTIN.into(),part:Part::Full,draft:Arc::new(draft)});
    };
    let mut shadow=step(DropShadow,"#24203e",0.56,6.);
    shadow.distance=13.;shadow.global=false;shadow.angle=128.;
    add("贴纸白边",65535,vec![step(Stroke,"#fffdf9",1.,7.),step(Stroke,"#3d3557",1.,10.),shadow.clone()]);
    let mut gold=step(GradientOverlay,"#9a4c18",1.,6.);
    gold.stops=Some([(0.,"#703316"),(0.23,"#f5b84b"),(0.46,"#fff3bf"),(0.57,"#b26322"),(0.79,"#ffe6a4"),(1.,"#99582d")]
        .into_iter().map(|(at,color)|fx::Stop{at,color:color.into(),opacity:1.,rgb16:None}).collect());
    let mut face=step(Bevel,"#8b4a26",0.78,8.5);
    face.depth=1.7;face.contour=Contour::Smooth;face.color2="#fff0bc".into();
    add("烫金浮雕",65535,vec![face,step(Stroke,"#784b26",0.92,2.),gold]);
    let mut edge=step(Stroke,"#eeffff",1.,3.);edge.side=Side::Center;
    add("霓虹轮廓",8192,vec![edge,step(InnerGlow,"#44f4ff",0.92,10.),step(OuterGlow,"#316aff",0.93,21.)]);
    let mut tone=step(Tone,"#162243",1.,8.);tone.tone_source=fx::ToneSource::Fixed;tone.density=0.41;
    add("漫画网点",65535,vec![step(Stroke,"#181d29",1.,2.5),tone,shadow]);
    let mut ink=step(LayerColor,"#1952b8",1.,1.);ink.color2="#def8ff".into();
    add("青蓝描稿",65535,vec![ink]);
    let mut dusk=step(GradientOverlay,"#50328a",1.,1.);dusk.color2="#f59868".into();dusk.angle=64.;
    add("暮色缎面",65535,vec![step(Satin,"#803759",0.52,9.),step(InnerGlow,"#ffdea1",0.64,7.),dusk]);
    let mut water=step(Watercolor,"#683559",0.85,11.);water.noise=0.55;
    add("水彩积色",54013,vec![water,step(ColorOverlay,"#c1779e",0.46,4.)]);
    let mut gummy=step(Bevel,"#a03569",0.65,9.);gummy.highlight=1.;gummy.contour=Contour::Half;
    add("透明软糖",28912,vec![gummy,step(InnerGlow,"#fff4e1",0.82,6.),step(ColorOverlay,"#e34777",0.6,4.)]);
    let mut emboss=step(Bevel,"#3a2f48",0.74,6.);emboss.invert=true;emboss.bevel=fx::Bevel::Emboss;
    add("雕刻凹槽",12012,vec![emboss,step(InnerShadow,"#1b1923",0.82,7.)]);
    let mut mesh=step(PatternOverlay,"#18383b",0.9,8.);mesh.color2="#fff0c7".into();mesh.pattern=Pattern::Cross;
    add("丝网印刷",65535,vec![step(Stroke,"#193834",1.,3.),mesh]);
    rows
}
