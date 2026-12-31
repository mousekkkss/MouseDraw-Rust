use super::*;
use std::collections::BTreeSet;
use mousedraw_paths as paths;
use serde_json::{Value,json};

pub fn references(d:&Document)->BTreeSet<LayerId>{
    d.layers.iter().filter(|l|paper::reference(l)).map(|l|l.id).collect()
}
/// Only the reference flag may change. Unknown legacy row keys survive.
pub fn assign_references(d:&mut Document,ids:&BTreeSet<LayerId>)->Result<()>{
    if ids.iter().any(|&id|d.layer(id).is_none()){return Err("参照图层已变化，请重新设置".into());}
    let mut rows=d.layers.clone();
    for row in &mut rows{
        let enabled=ids.contains(&row.id);
        if enabled==paper::reference(row){continue;}
        let mut v=match row.metadata.get(effect::OLD_ROW){
            None=>json!({}),
            Some(data) if data.len()<=8<<20=>serde_json::from_str(data).map_err(|_|"无法修改旧图层参数")?,
            _=>return Err("图层参数过大，未更改参照".into()),
        };
        let values=v.as_object_mut().ok_or("旧图层参数无效，未修改参照")?;
        if enabled{values.insert("reference".into(),true.into());}else{values.remove("reference");}
        if values.is_empty(){row.metadata.remove(effect::OLD_ROW);}
        else{row.metadata.insert(effect::OLD_ROW.into(),v.to_string().into());}
    }
    d.layers=rows;
    Ok(())
}

fn draft(l:&Layer)->bool{
    l.metadata.get(effect::OLD_ROW).filter(|s|s.len()<=8<<20&&s.contains("draft"))
        .and_then(|s|serde_json::from_str::<Value>(s).ok()).is_some_and(|v|v["draft"]==true)
}
fn eligible(d:&Document,l:&Layer,o:&Options)->bool{
    let is_paper=d.layers.first().is_some_and(|f|f.id==l.id)&&
        (matches!(l.name.trim(),"纸张"|"紙張"|"用纸"|"用紙")||l.name.trim().eq_ignore_ascii_case("paper")||paper::background(d).is_some());
    d.effective_visible(l.id)&&!(o.skip_paper&&is_paper||o.skip_active&&l.id==d.active||
        o.skip_locked&&(l.locked||d.ancestors(l.id).any(|p|p.locked))||o.skip_text&&effect::text(l)||o.skip_draft&&draft(l))
}

pub(super) struct Source{
    doc:Document,kind:sel::Source,pub(super) paths:Option<Selection>,
}
impl Source{
    pub(super) fn new(d:&Document,selected:&[LayerId],refs:Option<&BTreeSet<LayerId>>,o:&Options,w:&mut Work<'_>)->Result<Self>{
        w.checkpoint()?;
        let active=d.active_layer();
        let direct=o.reference==Reference::Layer||o.reference==Reference::Group&&active.parent.is_none();
        let mut doc=d.clone();
        let kind=if direct{
            if d.edit_mask{sel::Source::Mask(d.active)}else{sel::Source::Layer(d.active)}
        }else{
            let ids:BTreeSet<u64>=match o.reference{
                Reference::Selected=>selected.iter().copied().collect(),
                Reference::Reference=>refs.cloned().unwrap_or_else(||references(d)),
                Reference::Group=>active.parent.into_iter().collect(),
                _=>BTreeSet::new(),
            };
            if ids.is_empty()&&o.reference!=Reference::Visible{return Err("请先指定可见的参照图层".into());}
            let mut visible=0;
            for row in &mut doc.layers{
                if row.group{continue;}
                let scope=o.reference==Reference::Visible||ids.contains(&row.id)||d.ancestors(row.id).any(|p|ids.contains(&p.id));
                row.visible=scope&&eligible(d,row,o);
                visible+=usize::from(row.visible);
            }
            if visible==0{return Err("没有可用的参照图层，请检查可见性或排除条件".into());}
            if o.skip_paper||o.reference!=Reference::Visible{sel::Source::Merged}else{sel::Source::Visible}
        };
        let mut path_mask=None;
        if o.vector&&!(direct&&d.edit_mask){
            let size=d.dimensions();
            for row in &mut doc.layers{
                if row.group||(if direct{row.id!=d.active}else{!row.visible}){continue;}
                if !effect::vector(row){continue;}
                let Some(mut sketch)=paths::layer_vector(row)?else{continue;};
                sketch.items.retain(|c|c.nodes.len()>1&&c.opacity>0.);
                if sketch.items.is_empty(){continue;}
                for curve in &mut sketch.items{
                    curve.style=paths::Style{cap:paths::Cap::Round,join:paths::Join::Round,..Default::default()};
                    curve.color="#000000".into();curve.width=1.3;curve.opacity=1.;curve.filled=false;curve.stroked=true;
                }
                let lines=paths::project(&sketch,size,work(w))?;
                w.reserve(lines.len().saturating_mul(BYTES+96))?;
                if o.include_path{
                    let mask=path_mask.get_or_insert_with(||Selection::new(size,0));
                    for (key,tile) in lines.iter(){
                        w.checkpoint()?;
                        if mask.page(key).is_none(){w.reserve(sel::PAGE_BYTES+96)?;}
                        let mut page=mask.page(key).map_or_else(||vec![0;PIXELS],|a|a.to_vec());
                        for (dst,p) in page.iter_mut().zip(tile.rows().flatten()){*dst=(*dst).max(p[3]);}
                        mask.set_page(key,page)?;
                    }
                }
                row.pixels=lines;
            }
        }
        Ok(Self{doc,kind,paths:path_mask})
    }
    pub(super) fn reader(&self)->Result<sel::Reader<'_>>{sel::Reader::new(&self.doc,self.kind)}
    pub(super) fn empty(&self)->bool{
        match self.kind{
            sel::Source::Mask(_)=>self.doc.active_layer().mask.as_ref().is_some_and(Tiles::is_empty),
            sel::Source::Layer(_)=>self.doc.active_layer().pixels.is_empty(),
            _=>self.doc.layers.iter().all(|l|!l.visible||l.pixels.is_empty()&&!effect::adjustment(l)&&l.metadata.is_empty()),
        }
    }
}
