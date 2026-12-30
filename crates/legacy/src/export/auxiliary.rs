//! Old readers demand that every stored auxiliary surface is consumed by
//! a corresponding feature. Validate the switches before writing pages.
//! Import stays permissive so an unrecognised option can survive in MDS 2.
use super::*;
mod perspective;

const FILTER:&str="旧版无法还原此可编辑滤镜的参数或深度图，请保留 MDS 2 原稿";
const OBJECT:&str="旧版无法同时读取此智能对象的原稿、变换或其他图层类型，请保留 MDS 2 原稿";

fn gallery(v:&Value,lens:bool)->Result<bool> {
    let mode=v["mode"].as_str().ok_or(FILTER)?;
    if v["version"]!=1 || !matches!(mode,"lens"|"field"|"iris"|"tilt"|"spin"|"path")
        || (mode=="lens")!=lens
    {
        return Err(FILTER.into());
    }
    for key in ["field","iris","tilt","spin"] {
        if manifest::list(v,key)?.len()>32 { return Err(FILTER.into()); }
    }
    let paths=manifest::list(v,"path")?;
    if paths.len()>16 || paths.iter().any(|p|p["points"].as_array()
        .is_none_or(|nodes|!(2..=64).contains(&nodes.len())))
    {
        return Err(FILTER.into());
    }
    Ok(lens && matches!(v["lens"]["depth"].as_str(),Some("alpha"|"selection"|"mask"|"channel"|"luma")))
}

fn stack(row:&Value)->Result<()> {
    let steps=manifest::list(row,"filters")?;
    if steps.len()>24 || steps.is_empty()!=row["filterBase"].is_null() {
        return Err(FILTER.into());
    }
    for step in steps {
        let id=step["id"].as_str().filter(|s|!s.is_empty()).ok_or(FILTER)?;
        if !step["values"].is_array() {return Err(FILTER.into());}
        let needs_depth=match id {
            "lensBlur"|"blurGallery"=>gallery(&step["gallery"],id=="lensBlur")?,
            "liquify"=>{
                let mesh=&step["liquify"];
                let cols=count(&mesh["cols"])?;
                let rows=count(&mesh["rows"])?;
                if mesh["v"]!=1 || !(2..=1537).contains(&cols) || !(2..=1537).contains(&rows)
                    || cols*rows>1_150_000 || mesh["packed"].as_str().is_none_or(|s|
                        !(12..=((9*cols*rows+65536)*4).div_ceil(3)).contains(&s.len()))
                {
                    return Err(FILTER.into());
                }
                false
            }
            _=>false,
        };
        if needs_depth==step["depthMap"].is_null() {return Err(FILTER.into());}
    }
    Ok(())
}

fn is_text(t:&Value)->bool {
    t["value"].is_string() && t["font"].is_string()
        && ["x","y","size","spacing","stroke"].into_iter().all(|k|t[k].is_number())
}

pub(super) fn check(root:&Value,size:[u32;2])->Result<()> {
    if let Some(offset)=root.pointer("/cropSource/offset").filter(|v|!v.is_null())
        && ["x","y"].into_iter().any(|k|offset[k].as_f64().is_none_or(|v|v.abs()>=1e7))
    {
        return Err("裁剪原稿偏移超出旧版范围，请保留 MDS 2 原稿".into());
    }
    for row in manifest::list(root,"layers")? {
        let separate=is_text(&row["text"]) || row["adjustment"].is_object() || row["vector"].is_object()
            || row["vector"].is_array();
        let smart=nonnull(row,"smart");
        if let Some(smart)=smart
            && (separate || nonnull(smart,"sourceMap").is_some_and(|matrix|
                matrix.as_array().is_none_or(|v|v.len()!=6 ||
                    v.iter().any(|e|e.as_f64().is_none_or(|n|n.abs()>=1e8)))))
        {
            return Err(OBJECT.into());
        }
        if (separate || smart.is_some()) &&
            row.pointer("/gradient/fill/tile/attachment").is_some_and(|v|!v.is_null())
        {
            return Err("图案填充与其他图层类型冲突，旧版无法取回图案附件，请保留 MDS 2 原稿".into());
        }
        if !row["warpSelection"].is_null() && perspective::selected(&row["perspectiveWarp"],size).is_none() {
            return Err("旧版无法为当前透视变形还原选区面，请保留 MDS 2 原稿".into());
        }
        stack(row)?;
    }
    Ok(())
}
