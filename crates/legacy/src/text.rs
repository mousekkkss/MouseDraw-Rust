//! MDS 1 has an editable text field using the same units and UTF-16 range
//! convention as native text. Project the layout, never the font files.
use crate::*;
use mousedraw_canvas::Layer;
use mousedraw_typography::{METRICS,PathMode,Spec,TEXT};
use serde_json::json;
use std::sync::Arc;

const MARK:&str="nativeType";
const MAX:usize=4<<20;
const BAD:&str="旧版不能完整保留该文字的字体名称、字符范围、路径或排版参数，请保留 MDS 2 原稿";

fn font(name:&str)->bool {
    name.trim()==name && !name.contains('\'') && name.encode_utf16().count()<=160
}

fn check_ranges(s:&Spec)->Result<()> {
    if s.value.contains('\r') || !font(&s.character.font)
        || s.runs.iter().any(|r|r.style.empty()||r.style.font.as_deref().is_some_and(|name|!font(name)))
        || s.paragraphs.iter().any(|r|r.style.empty())
    {return Err(BAD.into());}
    let [a,b,c,d]=s.matrix.map(f64::from);
    if (a*d-b*c).abs()<=1e-10 {return Err(BAD.into());}
    // Neither reader should style just one half of a surrogate pair.
    let mut boundary=Vec::with_capacity(s.value.encode_utf16().count()+1);
    boundary.push(true);
    for c in s.value.chars() {
        if c.len_utf16()==2 {boundary.push(false);}
        boundary.push(true);
    }
    let ranges=s.runs.iter().map(|r|(r.start,r.end))
        .chain(s.paragraphs.iter().map(|r|(r.start,r.end)))
        .chain(s.ruby.iter().map(|r|(r.start,r.end)));
    for (a,b) in ranges {
        if !boundary[a as usize] || !boundary[b as usize] {return Err(BAD.into());}
    }
    if let Some(p)=&s.path {
        match p.mode {
            PathMode::Snapshot if p.name.encode_utf16().count()>160=>return Err(BAD.into()),
            PathMode::Curve|PathMode::Ellipse if !p.name.is_empty() || !p.nodes.is_empty()
                || p.closed!=(p.mode==PathMode::Ellipse)=>return Err(BAD.into()),
            _=>{}
        }
    }
    Ok(())
}

fn guides(data:&str,s:&Spec,scratch:&mut Budget)->Result<()> {
    if data.len()>512<<10 || s.path.is_some() || s.warp.active() {return Err(BAD.into());}
    let g=directory::parse_json(data.as_bytes(),scratch)?;
    let coords=|a:&Value,n:usize|a.as_array().is_some_and(|p|
        p.len()==n && p.iter().all(|v|v.as_f64().is_some_and(|x|x.abs()<=1e9)));
    let lines=g["baselines"].as_array().ok_or(BAD)?;
    if !coords(&g["frame"],4) || lines.len()>4096 || lines.iter().any(|v|
        v.as_array().is_none_or(|line|line.len()!=2 || line.iter().any(|a|!coords(a,2))))
    {return Err(BAD.into());}
    Ok(())
}

fn canonical(
    input:&str,original:&Value,metrics:Option<&str>,scratch:&mut Budget,reading:bool,
)->Result<String> {
    if input.len()>MAX {return Err(BAD.into());}
    directory::reserve_json(input.as_bytes(),scratch)?;
    scratch.spend(128<<10)?;
    let spec:Spec=serde_json::from_str(input).map_err(|_|BAD)?;
    spec.validate().map_err(|_|BAD)?;
    check_ranges(&spec)?;
    if let Some(g)=metrics {guides(g,&spec,scratch)?;}
    let serialized=serde_json::to_string(&spec).map_err(|_|BAD)?;
    if serialized.len()>MAX { return Err(BAD.into()); }
    if serialized!=input {
        // The typed schema rejects unknown semantics even if serde could
        // silently default, ignore or truncate the unrecognised field.
        let expected=directory::parse_json(serialized.as_bytes(),scratch)?;
        if &expected!=original {
            if !reading {return Err(BAD.into());}
            // Allow exactly the extra floating-point parse/format pass
            // used by the JSON directory writer.
            let wire=serde_json::to_vec(&expected).map_err(|_|BAD)?;
            if &directory::parse_json(&wire,scratch)?!=original {return Err(BAD.into());}
        }
    }
    Ok(serialized)
}

fn stamp(encoded:&str,metrics:Option<&str>)->String {
    let mut hash=Sha256::new();
    hash.update((encoded.len()as u64).to_le_bytes());
    hash.update(encoded.as_bytes());
    if let Some(data)=metrics {hash.update(data.as_bytes());}
    format!("{:x}",hash.finalize())
}

pub(crate) fn project(layer:&Layer,row:&mut Value,budget:&mut Budget)->Result<()> {
    let metrics=layer.metadata.get(METRICS).map(|s|s.as_ref());
    let Some(data)=layer.metadata.get(TEXT) else {
        return if metrics.is_some() {Err(BAD.into())} else {Ok(())};
    };
    if layer.group || nonnull(&row[manifest::STATE],MARK).is_some()
        || ["smart","text","vector","adjustment","gradient"].into_iter()
        .any(|key|nonnull(row,key).is_some()) || data.len()>MAX
    {return Err(BAD.into());}
    let visible=directory::parse_json(data.as_bytes(),budget)?;
    budget.spend(metrics.map_or(0,str::len)+512)?;
    let canonical=canonical(data,&visible,metrics,&mut Budget(budget.0),false)?;
    row["text"]=visible;
    row[manifest::STATE][MARK]=json!({
        "version":1,"digest":stamp(&canonical,metrics),"guides":metrics
    });
    Ok(())
}

pub(crate) struct Native {
    spec:Arc<str>,
    metrics:Option<Arc<str>>,
}
impl Native {
    pub(crate) fn apply(self,layer:&mut Layer) {
        layer.metadata.insert(TEXT.into(),self.spec);
        if let Some(metrics)=self.metrics {layer.metadata.insert(METRICS.into(),metrics);}
    }
}

pub(crate) fn restore(
    row:&mut Value,budget:&mut Budget,warnings:&mut Vec<String>
)->Result<Option<Native>> {
    let marker=&row[manifest::STATE][MARK];
    if marker["version"]!=1 {return Ok(None);}
    let try_restore=||->Result<Native>{
        let metrics=marker["guides"].as_str();
        if metrics.is_none()&&!marker["guides"].is_null() {return Err(BAD.into());}
        let mut scratch=Budget(budget.0);
        let input=serde_json::to_string(&row["text"]).map_err(|_|BAD)?;
        scratch.spend(input.len())?;
        let data=canonical(&input,&row["text"],metrics,&mut scratch,true)?;
        if marker["digest"]!=stamp(&data,metrics){return Err(BAD.into());}
        Ok(Native{spec:data.into(),metrics:metrics.map(Arc::from)})
    };
    let native=match try_restore() {
        Ok(text)=>Some(text),
        Err(reason) if reason==BUDGET=>return Err(reason),
        Err(_)=>{
            if !warnings.iter().any(|s|s.contains("原生文字基线")){
                warnings.push("文字在旧版中已更改或排版标记失效，保留旧版参数及原像素，未沿用原生文字基线".into());
            }
            None
        }
    };
    // Do not leave a second editable recipe behind. Rasterizing a
    // restored layer must not resurrect its old text on a later save.
    if native.is_some() {
        row.as_object_mut().ok_or(BAD)?.remove("text");
    }
    row[manifest::STATE].as_object_mut().ok_or(BAD)?.remove(MARK);
    Ok(native)
}
