//! A deliberately small grammar for user-selected device preferences.
//! There is no database discovery and no path, network or brush setting.
use super::Desk;
use crate::{gesture::Barrel,shell::{Mode,Theme}};
use serde::Deserialize;
use std::collections::BTreeSet;
#[cfg(test)]mod tests;

pub const IMPORT_LIMIT:usize=128<<10;
const INVALID:&str="只接受白名单内的旧版设备设置。请检查重复字段、类型、范围以及嵌套内容，勿选择整个配置库。";
type Result<T>=std::result::Result<T,String>;
type Preset=(String,u32,u32,u32);

#[derive(Default,Deserialize)]
#[serde(default,deny_unknown_fields,rename_all="camelCase")]
struct Input{
    #[serde(alias="md:layout")] layout:Option<String>,
    #[serde(alias="md:theme")] theme:Option<String>,
    #[serde(alias="md:canvasLook")] canvas_look:Option<String>,
    #[serde(alias="md:libraryLook")] library_look:Option<String>,
    #[serde(alias="md:sliderSide")] slider_side:Option<String>,
    #[serde(alias="md:floatPos")] float_pos:Option<Position>,
    #[serde(alias="md:padFooter")] pad_footer:Option<bool>,
    #[serde(alias="md:padLayerStrip")] pad_layer_strip:Option<bool>,
    #[serde(alias="md:brushFlash")] brush_flash:Option<bool>,
    #[serde(alias="md:desktopDockCollapsed")] desktop_dock_collapsed:Option<bool>,
    #[serde(alias="md:pinned")] pinned:Option<bool>,
    #[serde(alias="md:reduced")] reduced:Option<bool>,
    #[serde(alias="md:tapUndo")] tap_undo:Option<bool>,
    #[serde(alias="md:tapRedo")] tap_redo:Option<bool>,
    #[serde(alias="md:quickPick")] quick_pick:Option<bool>,
    #[serde(alias="md:tapFocus")] tap_focus:Option<bool>,
    #[serde(alias="md:penCalibration")] pen_calibration:Option<Calibration>,
    #[serde(alias="md:drawingPerformance")] drawing_performance:Option<Pen>,
    #[serde(alias="md:tools")] tools:Option<Tools>,
    #[serde(alias="md:autosave")] autosave:Option<u32>,
    #[serde(alias="md:canvasPresets")] canvas_presets:Option<Vec<Preset>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Position{x:f64,y:f64}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Calibration{floor:f64,peak:f64,exponent:f64,side:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields,rename_all="camelCase")]
struct Pen{
    brush_cursor:Option<bool>,hover:Option<bool>,predict:Option<bool>,left_hand:Option<bool>,
    palm_guard:Option<bool>,auto_pan:Option<bool>,
    // Older full workbench exports can include these boolean-only device hints.
    // The current engine schedules them independently. Do not apply them.
    low_latency:Option<bool>,dynamic:Option<bool>,adaptive_smoothing:Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields,rename_all="camelCase")]
struct Tools{fg:Option<String>,bg:Option<String>,pen_only:Option<bool>}

#[derive(Clone)]
enum Change{
    Layout(Mode),Theme(Theme),Slider(bool),Pos([f32;2]),Footer(bool),Strip(bool),Panel(bool),
    Pin(bool),Reduced(bool),Flash(bool),Undo(bool),Redo(bool),Pick(bool),Focus(bool),
    Pressure(f32,f32,f32,Barrel),Cursor(bool),Hover(bool),Predict(bool),Palm(bool),EdgePan(bool),
    Color([u8;3]),Background([u8;3]),Finger(bool),Delay(u32),Presets(Vec<Preset>),
}
impl Change{
    fn apply(&self,d:&mut Desk){
        match *self{
            Self::Layout(mode)=>d.choose_layout(mode),
            Self::Theme(theme)=>d.set_theme(theme),
            Self::Slider(right)=>{
                d.shell.options.slider_right=Some(right);
                d.shell.options.floating=None;
            }
            Self::Pos(v)=>d.shell.options.floating=Some(v),
            Self::Footer(v)=>d.shell.options.footer=v,
            Self::Strip(v)=>{
                d.shell.layer_strip=v;
                d.shell.options.pad_layer_strip=v;
            }
            Self::Panel(v)=>d.panel=v,
            Self::Pin(v)=>d.shell.options.pinned=v,
            Self::Reduced(v)=>d.shell.options.reduced=v,
            Self::Flash(v)=>d.shell.options.brush_flash=v,
            Self::Undo(v)=>d.controls.tap_undo=v,
            Self::Redo(v)=>d.controls.tap_redo=v,
            Self::Pick(v)=>d.controls.hold_pick=v,
            Self::Focus(v)=>d.controls.tap_focus=v,
            Self::Pressure(a,b,c,side)=>{
                d.controls.floor=a;d.controls.peak=b;d.controls.exponent=c;d.controls.barrel=side;
            }
            Self::Cursor(v)=>d.shell.options.brush_outline=Some(v),
            Self::Hover(v)=>d.controls.hover=v,
            Self::Palm(v)=>d.controls.palm_guard=v,
            Self::EdgePan(v)=>d.controls.auto_pan=v,
            Self::Predict(v)=>d.prediction=v,
            Self::Color(v)=>d.color=v,
            Self::Background(v)=>d.background=v,
            Self::Finger(v)=>d.finger_paint=v,
            Self::Delay(v)=>d.projects.delay_ms=v,
            Self::Presets(ref items)=>d.projects.presets=items.clone(),
        }
    }
}
#[derive(Default)]
struct Section(Vec<String>,Vec<Change>);
impl Section{
    fn add(&mut self,c:Change,detail:impl Into<String>){
        self.0.push(detail.into());self.1.push(c);
    }
    fn flag(&mut self,v:Option<bool>,set:fn(bool)->Change,name:&str){
        if let Some(v)=v{self.add(set(v),format!("{name}{}",if v{"开"}else{"关"}));}
    }
}
#[derive(Clone,Default)]
pub struct ImportPreview{
    pub groups:Vec<(String,String)>,
    changes:Vec<Vec<Change>>,
}
impl ImportPreview{
    fn push(&mut self,title:&str,section:Section){
        if !section.1.is_empty(){
            self.groups.push((title.into(),section.0.join("、")));
            self.changes.push(section.1);
        }
    }
}

fn layout(p:&Input)->Result<Section>{
    let mut s=Section::default();
    if let Some(v)=&p.layout{
        let mode=match v.as_str(){
            "desktop"=>Mode::Desktop,"pad"=>Mode::Tablet,"float"=>Mode::Float,"sketch"=>Mode::Sketch,
            _=>return Err(INVALID.into()),
        };
        s.add(Change::Layout(mode),format!("{}布局",mode.title()));
    }
    let mut theme=None;
    for v in [p.theme.as_ref(),p.canvas_look.as_ref(),p.library_look.as_ref()].into_iter().flatten(){
        let next=match v.as_str(){
            "dark"=>Theme::Dark,"pearl"=>Theme::Light,
            "system"=>return Err("请明确选择 dark 或 pearl，当前工作台不支持跟随系统切换外观".into()),
            _=>return Err(INVALID.into()),
        };
        if theme.replace(next).is_some_and(|prior|prior!=next){
            return Err("当前画布和工程库共用外观，请仅保留一种主题".into());
        }
    }
    if let Some(t)=theme{s.add(Change::Theme(t),if t==Theme::Light{"统一浅色"}else{"统一深色"});}
    let side=match p.slider_side.as_deref(){Some("left")=>Some(false),Some("right")=>Some(true),None=>None,_=>return Err(INVALID.into())};
    let hand=p.drawing_performance.as_ref().and_then(|v|v.left_hand);
    if let (Some(a),Some(b))=(side,hand)&&a!=b{return Err("滑杆位置与左手布局冲突，请保留其中一项".into());}
    if let Some(v)=side.or(hand){s.add(Change::Slider(v),if v{"滑杆靠右"}else{"滑杆靠左"});}
    if let Some(v)=&p.float_pos{
        if !(0.0..=1.).contains(&v.x)||!(0.0..=1.).contains(&v.y){return Err(INVALID.into());}
        s.add(Change::Pos([v.x as f32,v.y as f32]),format!("悬浮工具条位于水平 {:.0}%、垂直 {:.0}%",100.*v.x,100.*v.y));
    }
    s.flag(p.pad_footer,Change::Footer,"底栏");
    s.flag(p.pad_layer_strip,Change::Strip,"图层缩略条");
    s.flag(p.brush_flash,Change::Flash,"画笔实时预览");
    s.flag(p.desktop_dock_collapsed.map(|b|!b),Change::Panel,"右栏");
    s.flag(p.pinned,Change::Pin,"固定面板");
    s.flag(p.reduced,Change::Reduced,"减少动效");
    Ok(s)
}
fn pressure(p:&Input)->Result<Section>{
    let mut s=Section::default();
    if let Some(v)=&p.pen_calibration{
        let (a,b,c)=(v.floor,v.peak,v.exponent);
        if !(0.0..=0.4).contains(&a)||!(0.1..=1.).contains(&b)||b+1e-12<a+0.1||!(0.3..=3.).contains(&c){
            return Err("笔压起点、终点或曲线超出范围".into());
        }
        let (barrel,title)=match v.side.as_str(){
            "pick"=>(Barrel::Pick,"取色"),"erase"=>(Barrel::Erase,"橡皮"),
            "smudge"=>(Barrel::Smudge,"涂抹"),"undo"=>(Barrel::Undo,"撤销"),
            "recent"=>(Barrel::Recent,"最近使用"),"ignore"=>(Barrel::Ignore,"禁用"),
            _=>return Err(INVALID.into()),
        };
        s.add(Change::Pressure(a as f32,b as f32,c as f32,barrel),format!("压感 {a} 至 {b}，指数 {c}，侧键{title}"));
    }
    if let Some(v)=&p.drawing_performance{
        s.flag(v.brush_cursor,Change::Cursor,"笔刷光标");
        s.flag(v.hover,Change::Hover,"悬停笔尖");
        s.flag(v.palm_guard,Change::Palm,"防止手掌误触");
        s.flag(v.auto_pan,Change::EdgePan,"手写笔靠近边缘自动平移");
        s.flag(v.predict,Change::Predict,"短距预测");
        if v.low_latency.is_some() || v.dynamic.is_some() || v.adaptive_smoothing.is_some() {
            s.0.push("旧版性能选项不导入".into());
        }
    }
    Ok(s)
}
fn rgb(hex:&str)->Result<[u8;3]>{
    let code=hex.strip_prefix('#').filter(|v|v.len()==6&&v.bytes().all(|b|b.is_ascii_hexdigit())).ok_or(INVALID)?;
    let [_,r,g,b]=u32::from_str_radix(code,16).map_err(|_|INVALID)?.to_be_bytes();
    Ok([r,g,b])
}
fn presets(items:Vec<Preset>)->Result<Section>{
    if items.is_empty()||items.len()>512{return Err("常用尺寸数量应在 1 到 512 项之间".into());}
    let mut names=BTreeSet::new();
    for (name,w,h,dpi) in &items{
        let good_name=!name.is_empty()&&name.trim()==name&&name.encode_utf16().count()<=40
            &&name.chars().all(|c|c.is_alphanumeric()||" -_×（）()".contains(c))
            &&name.split(|c:char|!c.is_ascii_alphanumeric()).all(|s|s.len()<=16)
            &&!name.to_ascii_lowercase().starts_with("sk-");
        if !good_name||!names.insert(name.to_lowercase())
            ||!(1..=16384).contains(w)||!(1..=16384).contains(h)
            ||*w as u64 * *h as u64>67_108_864||!(1..=2400).contains(dpi){
            return Err("常用尺寸名称重复、包含不支持的字符，或画布尺寸超限".into());
        }
    }
    let mut s=Section::default();
    let first=items.iter().take(3).map(|(name,w,h,dpi)|format!("{name} {w}×{h}，{dpi} dpi")).collect::<Vec<_>>().join("、");
    let detail=format!("用 {} 项替换本机自定义尺寸，包括 {first}",items.len());
    s.add(Change::Presets(items),detail);
    Ok(s)
}

/// Validate the selected UTF-8 JSON once. Selection and confirmation refer
/// to these decoded values even if the source file is replaced in between.
pub fn preview_import(raw:&[u8])->Result<ImportPreview>{
    if raw.is_empty()||raw.len()>IMPORT_LIMIT{return Err("请选择不超过 128 KiB 的设备设置 JSON".into());}
    let bytes=raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    // serde's struct visitor can accept positional arrays. These documents
    // must consist of named fields. Derive also rejects duplicate aliases
    // on the original byte stream, including inside a calibration record.
    let p:Input=serde_json::from_slice(bytes).map_err(|_|INVALID)?;
    let obj:serde_json::Value=serde_json::from_slice(bytes).map_err(|_|INVALID)?;
    for (key,value) in obj.as_object().ok_or(INVALID)?{
        if value.is_null(){return Err(INVALID.into());}
        if matches!(key.strip_prefix("md:").unwrap_or(key),"tools"|"penCalibration"|"drawingPerformance"|"floatPos"){
            let map=value.as_object().ok_or(INVALID)?;
            if map.is_empty()||map.values().any(serde_json::Value::is_null){return Err(INVALID.into());}
        }
    }
    let mut out=ImportPreview::default();
    out.push("外观与布局",layout(&p)?);
    let mut s=Section::default();
    s.flag(p.tap_undo,Change::Undo,"双指撤销");
    s.flag(p.tap_redo,Change::Redo,"三指重做");
    s.flag(p.quick_pick,Change::Pick,"长按取色");
    s.flag(p.tap_focus,Change::Focus,"四指专注");
    out.push("手势",s);
    out.push("笔压、侧键与笔尖",pressure(&p)?);
    if let Some(v)=p.tools{
        let mut s=Section::default();
        s.flag(v.pen_only.map(|b|!b),Change::Finger,"允许手指绘画");
        if let Some(hex)=v.fg{s.add(Change::Color(rgb(&hex)?),format!("前景 {hex}"));}
        if let Some(hex)=v.bg{s.add(Change::Background(rgb(&hex)?),format!("背景 {hex}"));}
        out.push("绘画与颜色",s);
    }
    if let Some(ms)=p.autosave{
        if !(250..=3000).contains(&ms){return Err("自动保存间隔应为 250 至 3000 毫秒".into());}
        let mut s=Section::default();s.add(Change::Delay(ms),format!("间隔 {ms} 毫秒"));
        out.push("自动保存",s);
    }
    if let Some(items)=p.canvas_presets{out.push("新建画布预设",presets(items)?);}
    if out.groups.is_empty(){return Err("没有可导入的设备偏好".into());}
    Ok(out)
}
#[cfg(test)]
#[test]
fn palm_guard_accepts_only_explicit_workbench_device_hints() {
    let plan=preview_import(br#"{"md:drawingPerformance":{"palmGuard":false,"lowLatency":true,
        "predict":true,"dynamic":true,"adaptiveSmoothing":true,"brushCursor":false,
        "hover":true,"autoPan":false,"leftHand":false}}"#).unwrap();
    assert!(plan.groups.iter().any(|(_,details)|details.contains("防止手掌误触关")));
    assert!(plan.changes.iter().flatten().any(|change|matches!(change, Change::Palm(false))));
    assert!(plan.changes.iter().flatten().any(|change|matches!(change, Change::EdgePan(false))));
    let pan=preview_import(br#"{"drawingPerformance":{"autoPan":true}}"#).unwrap();
    assert!(pan.groups.iter().any(|(_,details)|details.contains("边缘自动平移开")));
    assert!(pan.changes.iter().flatten().any(|change|matches!(change, Change::EdgePan(true))));
    assert!(preview_import(br#"{"drawingPerformance":{"autoPan":1}}"#).is_err());
    assert!(preview_import(br#"{"drawingPerformance":{"palmGuard":"off"}}"#).is_err());
    assert!(preview_import(br#"{"drawingPerformance":{"palmGuard":true,"foreign":true}}"#).is_err());
}
impl Desk{
    pub fn apply_preferences_import(&mut self,preview:&ImportPreview,enabled:&[bool])->Result<()>{
        if enabled.len()!=preview.changes.len()||!enabled.iter().any(|v|*v){return Err("请先选择要导入的设置".into());}
        if self.preferences.sink.is_none()&&let Some(note)=self.preferences.recovery_notice(){return Err(note.into());}
        if self.input.contact.is_some(){return Err("请先结束当前笔画".into());}
        if self.selections.underlying_tool().is_some(){return Err("请先退出快速蒙版，再应用设备设置".into());}
        for (changes,selected) in preview.changes.iter().zip(enabled){
            if *selected{for change in changes{change.apply(self);}}
        }
        self.configure_ui();
        self.context.request_repaint();
        Ok(())
    }
}
