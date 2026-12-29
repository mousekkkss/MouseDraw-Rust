
//! Browsing the layer stack is a read-only projection. In particular, a
//! filtered search can show a folded descendant without unfolding its group.
use super::*;
use mousedraw_canvas::effect;
use std::sync::{Arc,Weak};
use serde::de::IgnoredAny;

pub(super) const KINDS:[(Filter,Icon,&str);7]=[
    (Filter::Pixels,Icon::Image,"像素图层"),
    (Filter::Adjust,Icon::Contrast,"调整图层"),
    (Filter::Text,Icon::Type,"文字图层"),
    (Filter::Shape,Icon::Square,"形状与矢量"),
    (Filter::Smart,Icon::Box,"智能对象"),
    (Filter::Appearance,Icon::Blend,"图层效果"),
    (Filter::Masked,Icon::CircleDot,"带蒙版的图层"),
];
const MORE:[(Filter,&str);5]=[(Filter::All,"全部类型"),(Filter::Content,"含像素"),
    (Filter::Visible,"可见图层"),(Filter::Locked,"已锁定"),(Filter::Clipped,"剪贴图层")];
const NAMES:[&str;12]=["无颜色","红色","橙色","黄色","绿色","蓝色","紫色","灰色","海沫绿","靛蓝","洋红","紫红"];

pub(super) fn swatch(tag:u8)->Option<C>{
    let text=mousedraw_canvas::LAYER_TAGS.get((tag as usize).checked_sub(1)?)?;
    let [_,r,g,b]=u32::from_str_radix(&text[1..],16).ok()?.to_be_bytes();
    Some(C::from_rgb(r,g,b))
}
fn palette(ui:&mut Ui,selected:Option<u8>,any:bool)->Option<Option<u8>>{
    let mut choice=None;
    if any&&command(ui,if selected.is_none(){"✓  所有颜色"}else{"    所有颜色"},true){choice=Some(None);}
    ui.horizontal(|ui|{
        ui.spacing_mut().item_spacing.x=2.;
        for (i,title)in NAMES.iter().enumerate(){
            let tag=i as u8;
            let (r,hit)=ui.allocate_exact_size(vec2(18.,25.),Sense::click());
            let at=r.center();
            let outline=if selected==Some(tag)||hit.hovered(){ui.visuals().text_color()}else{ui.visuals().weak_text_color()};
            if let Some(c)=swatch(tag){ui.painter().circle_filled(at,6.,c);}
            else{ui.painter().circle_stroke(at,5.,Stroke::new(1.,outline));ui.painter().line_segment([at+vec2(-4.,4.),at+vec2(4.,-4.)],Stroke::new(1.,outline));}
            if selected==Some(tag)||hit.hovered(){ui.painter().circle_stroke(at,8.,Stroke::new(1.25,outline));}
            if hit.on_hover_text(*title).clicked(){choice=Some(Some(tag));}
        }
    });
    choice
}
#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub(super) enum Filter{
    #[default]All,Pixels,Adjust,Text,Shape,Smart,Appearance,Content,Visible,Locked,Clipped,Masked,
}
impl Filter{
    fn name(self)->&'static str{
        KINDS.into_iter().find(|k|k.0==self).map(|k|k.2)
            .or_else(||MORE.into_iter().find(|k|k.0==self).map(|k|k.1)).unwrap_or("全部图层")
    }
}
// Inspect the presence of top-level properties only. Loading a text engine
// or compiling a style for each layer would stall a long list while typing.
#[derive(Default,serde::Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Record{
    text:Option<IgnoredAny>,vector:Option<IgnoredAny>,comic:Option<IgnoredAny>,
    filter_base:Option<IgnoredAny>,filters:Option<IgnoredAny>,style:Option<IgnoredAny>,
    gradient:Option<IgnoredAny>,adjustment:Option<IgnoredAny>,
    smart:Option<SmartFlag>,
}
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SmartFlag{Flag(bool),Object(IgnoredAny)}
#[derive(Default,Clone,Copy)]
struct Flags{smart:bool,text:bool,adjust:bool,vector:bool,fx:bool}
impl From<Record> for Flags{
    fn from(row:Record)->Self{
        Self{
            smart:matches!(row.smart,Some(SmartFlag::Flag(true)|SmartFlag::Object(_))),
            text:row.text.is_some(),adjust:row.adjustment.is_some()||row.gradient.is_some(),
            vector:row.vector.is_some()||row.comic.is_some(),
            fx:row.filter_base.is_some()||row.filters.is_some()||row.style.is_some(),
        }
    }
}
#[derive(Default)]
pub(super) struct Categories(HashMap<LayerId,(Weak<str>,Flags)>);
impl Categories{
    fn inspect(&mut self,l:&Layer)->Flags{
        let Some(value)=l.metadata.get(effect::OLD_ROW)else{return Flags::default()};
        if let Some((key,row))=self.0.get(&l.id)&&std::ptr::eq(key.as_ptr(),Arc::as_ptr(value)){
            return *row
        }
        let row=Flags::from(serde_json::from_str::<Record>(value).unwrap_or_default());
        if self.0.len()>=mousedraw_canvas::MAX_LAYERS{self.0.retain(|_,(key,_)|key.strong_count()>0);}
        self.0.insert(l.id,(Arc::downgrade(value),row));
        row
    }
    fn accepts(&mut self,l:&Layer,filter:Filter)->bool{
        match filter{
            Filter::All=>true,Filter::Content=>!l.pixels.is_empty(),Filter::Visible=>l.visible,
            Filter::Locked=>l.locked,Filter::Clipped=>l.clip,Filter::Masked=>l.mask.is_some(),
            Filter::Appearance=>l.metadata.contains_key(effect::STACK)||self.inspect(l).fx,
            _ if l.group=>false,
            _=>{
                let flags=self.inspect(l);
                let kind=if l.metadata.contains_key(effect::SMART)||flags.smart{Filter::Smart}
                    else if l.metadata.contains_key(effect::ADJUSTMENT)||flags.adjust{Filter::Adjust}
                    else if l.metadata.contains_key(effect::TEXT)||flags.text{Filter::Text}
                    else if flags.vector{Filter::Shape}else{Filter::Pixels};
                kind==filter
            }
        }
    }
}
impl LayerPanel{
    pub(super) fn filtering(&self)->bool{
        self.tag.is_some()||self.filter!=Filter::All||!self.query.trim().is_empty()
    }
    pub(super) fn reset_filter(&mut self){
        self.filter=Filter::All;self.tag=None;self.query.clear();self.search=false;self.focus_query=false;
    }
    pub(super) fn toggle_search(&mut self){
        self.search=!self.search;
        self.focus_query=self.search;
        if !self.search{self.query.clear();}
    }
    pub(super) fn row_ids(&mut self,doc:&Document,strip:bool)->Vec<LayerId>{
        if !self.selected.is_empty(){
            let current=doc.layers.iter().map(|l|l.id).collect::<HashSet<_>>();
            self.selected.retain(|id|current.contains(id));
        }
        let mut rows=if !strip&&self.filtering(){
            let q=self.query.trim().to_lowercase();
            let only=self.isolated.as_ref();
            let filter=self.filter;
            doc.tree_order(true).into_iter().filter_map(|i|{
                let l=&doc.layers[i];
                (only.is_none_or(|s|s.contains(&l.id))&&self.tag.is_none_or(|t|l.tag==t)
                    &&(q.is_empty()||l.name.to_lowercase().contains(&q))
                    &&self.categories.accepts(l,filter)).then_some(l.id)
            }).collect::<Vec<_>>()
        }else{self.list_ids(doc)};
        if self.isolated.is_none()&&paper::background(doc).is_none()&&(doc.paper.is_some()||paper::hidden(doc).is_some())
            &&(strip||self.tag.is_none_or(|t|t==0)
                &&(self.query.trim().is_empty()||paper::title(doc).to_lowercase().contains(&self.query.trim().to_lowercase()))
                &&match self.filter{
                    Filter::All|Filter::Pixels|Filter::Locked=>true,
                    Filter::Visible=>doc.paper.is_some(),_=>false
                }){rows.push(PAPER);}
        rows
    }
    pub(super) fn options_filter(&mut self,ui:&mut Ui){
        for (v,label)in MORE{
            if command(ui,&format!("{}  {label}",if v==self.filter{"✓"}else{" "}),true){self.filter=v;}
        }
        ui.separator();
        ui.small("按颜色筛选");
        if let Some(v)=palette(ui,self.tag,true){self.tag=v;ui.close_menu();}
        if command(ui,"清除筛选",self.filtering()||self.search||self.isolated.is_some()){self.reset_filter();self.isolated=None;}
    }
    pub(super) fn tag_menu(&mut self,ui:&mut Ui,desk:&mut Desk){
        let tag=desk.editor.doc().active_layer().tag;
        ui.menu_button("颜色标记",|ui|{
            if let Some(Some(v))=palette(ui,Some(tag),false){
                self.run(desk,Action::Tag(v));ui.close_menu();
            }
        });
        ui.menu_button("图层筛选",|ui|self.options_filter(ui));
    }
    pub(super) fn query_field(&mut self,ui:&mut Ui,r:Rect,c:Chrome){
        if self.search{
            let res=ui.put(r,egui::TextEdit::singleline(&mut self.query).hint_text("查找图层").char_limit(120));
            if std::mem::take(&mut self.focus_query){res.request_focus();}
            if res.lost_focus()&&ui.input(|i|i.key_pressed(Key::Escape)){self.reset_filter();}
            else if res.lost_focus()&&ui.input(|i|i.key_pressed(Key::Enter)){self.jump_first=true;}
        }else{
            let tag=self.tag.and_then(|t|NAMES.get(t as usize).copied());
            let kind=if self.filter==Filter::All&&tag.is_some(){""}else{self.filter.name()};
            label(ui,r,&format!("{kind} {}",tag.unwrap_or("")),12.,c.sub);
        }
    }
    pub(super) fn filter_line(&mut self,ui:&mut Ui,r:Rect,c:Chrome){
        self.query_field(ui,cell(r.left(),r.top(),(r.width()-92.).max(50.),r.height()),c);
        if c.icon(ui,cell(r.right()-23.,r.top(),23.,r.height()),"清除筛选",Icon::X,14.,false).clicked(){
            self.reset_filter();self.isolated=None;
        }
    }
}
impl LayerPanel{
    pub(super) fn select_result(&mut self,desk:&mut Desk,rows:&[LayerId]){
        if std::mem::take(&mut self.jump_first)&&let Some(&id)=rows.iter().find(|&&id|id!=PAPER){
            self.selected.clear();
            desk.finish_ink();
            desk.editor.activate(id);
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn folded_results_refresh_after_single_metadata_edits_without_unfolding(){
        let mut d=Document::new(52,30,mousedraw_canvas::Depth::Eight).unwrap();
        d.paper=None;
        let mut text=Layer::empty(2,"Title");
        text.tag=10;
        text.metadata.insert(effect::OLD_ROW.into(),r#"{"text":{},"style":{}}"#.into());
        text.parent=Some(3);
        let mut folder=Layer::empty(3,"组");folder.group=true;folder.expanded=false;
        d.layers.extend([text,folder]);
        let mut p=LayerPanel::default();
        assert_eq!(p.row_ids(&d,false),[3,1]);
        p.filter=Filter::Text;
        assert_eq!(p.row_ids(&d,false),[2]);
        p.query=" tItLe  ".into();p.tag=Some(10);p.filter=Filter::Appearance;
        assert_eq!(p.row_ids(&d,false),[2]);
        p.tag=Some(11);
        assert!(p.row_ids(&d,false).is_empty());
        p.tag=None;
        d.layers[1].metadata.insert(effect::OLD_ROW.into(),r#"{"gradient":{},"smart":false}"#.into());
        assert!(p.row_ids(&d,false).is_empty());
        p.filter=Filter::Adjust;
        assert_eq!(p.row_ids(&d,false),[2]);
        p.reset_filter();
        assert_eq!(p.row_ids(&d,false),[3,1]);
        assert!(!d.layers[2].expanded);
    }
    #[test]
    fn select_all_and_next_respect_the_searched_rows(){
        let mut d=Desk::new(Default::default(),false,None);
        let mut p=LayerPanel::default();
        d.editor.add_layer().unwrap();d.editor.add_layer().unwrap();
        d.editor.edit("标签",|d|{d.layers[0].tag=11;d.layers[2].tag=11;Ok(())}).unwrap();
        p.tag=Some(11);assert!(p.invoke(&mut d,180));
        assert_eq!(p.selected_layers(d.editor.doc()),[1,3]);
        p.invoke(&mut d,158);assert_eq!(d.editor.doc().active,1);
        p.invoke(&mut d,157);assert_eq!(d.editor.doc().active,3);
        assert_eq!(swatch(11),Some(C::from_rgb(239,78,193)));
        assert_eq!(swatch(0),None);assert_eq!(swatch(255),None);
    }
}
