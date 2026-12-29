//! Appearance switches shared by ASL blend options and PSD layer records.
use super::*;
use fx::{Band,Knockout,Gate};
const NAMES:[&str;4]=["Gry ","Rd  ","Grn ","Bl  "];
const SRC:[&str;4]=["SrcB","Srcl","SrcW","Srcm"];
const DST:[&str;4]=["DstB","Dstl","DstW","Dstt"];

pub(crate) fn encode(style:&Style,alpha:u16,fill:u16,blend:Blend)->Field{
    let knockout=match style.knockout{Knockout::None=>"None",Knockout::Shallow=>"shallow",Knockout::Deep=>"deep"};
    let mut options=Fields::from([
        ("Md  ".into(),mode(blend)),
        ("Opct".into(),percent(f64::from(alpha)/65535.)),
        ("fillOpacity".into(),percent(f64::from(fill)/65535.)),
        ("knockout".into(),Field::choice("knockout",knockout)),
        ("blendInterior".into(),Field::Bool(style.interior_as_group)),
        ("blendClipped".into(),Field::Bool(style.clipped_as_group)),
        ("transparencyShapesLayer".into(),Field::Bool(style.transparency_shapes)),
        ("layerMaskAsGlobalMask".into(),Field::Bool(style.mask_hides_effects)),
        ("vectorMaskAsGlobalMask".into(),Field::Bool(style.vector_hides_effects)),
    ]);
    let restrict:Vec<_>=NAMES[1..].iter().zip(style.channels).filter(|(_,active)|!*active)
        .map(|(&name,_)|Field::choice("Chnl",name)).collect();
    if !restrict.is_empty(){options.insert("channelRestrictions".into(),Field::List(restrict));}
    let mut ranges=Vec::new();
    for (band,name) in Band::ALL.iter().zip(NAMES){
        let Some(gate)=style.blend_if.get(band).filter(|g|g.active()) else{continue};
        let mut d=Fields::from([("Chnl".into(),Field::Channel(name.into()))]);
        for (key,n) in SRC.into_iter().zip(gate.source).chain(DST.into_iter().zip(gate.under)){
            d.insert(key.into(),Field::Int(i32::from(n)));
        }
        ranges.push(Field::Object("Blnd".into(),d));
    }
    if !ranges.is_empty(){options.insert("Blnd".into(),Field::List(ranges));}
    Field::Object("blendOptions".into(),options)
}
pub(crate) fn decode(f:&Fields,style:&mut Style)->Res<(u16,u16,Blend)>{
    style.interior_as_group=flag(f,"blendInterior",false);
    style.clipped_as_group=flag(f,"blendClipped",true);
    style.transparency_shapes=flag(f,"transparencyShapesLayer",true);
    style.mask_hides_effects=flag(f,"layerMaskAsGlobalMask",false);
    style.vector_hides_effects=flag(f,"vectorMaskAsGlobalMask",false);
    style.knockout=match get(f,"knockout"){Some("shallow")=>Knockout::Shallow,Some("deep")=>Knockout::Deep,_=>Knockout::None};
    for field in list(f,"channelRestrictions").unwrap_or_default(){
        let key=match field{Field::Enum(_,k)|Field::Channel(k)=>k,_=>continue};
        if let Some(i)=NAMES[1..].iter().position(|&name|name==key.as_str()){style.channels[i]=false;}
    }
    for row in list(f,"Blnd").unwrap_or_default(){
        let d=record(row).ok_or(BAD)?;
        let key=match d.get("Chnl"){
            Some(Field::Channel(k)|Field::Enum(_,k))=>k.as_str(),None=>"Gry ",_=>continue,
        };
        let Some(index)=NAMES.iter().position(|&k|k==key)else{continue};
        let split=|keys:[&str;4]|std::array::from_fn(|i|number(d,keys[i],f64::from(fx::OPEN[i])).round()as u8);
        style.blend_if.insert(Band::ALL[index],Gate{source:split(SRC),under:split(DST)});
    }
    let opacity=|key:&str|(amount(f,key,1.)*65535.).round()as u16;
    Ok((opacity("Opct"),opacity("fillOpacity"),read_mode(f,"Md  ",Blend::Normal)))
}
