use super::*;
use mousedraw_workset::Context as Work;

#[test]
fn include_exclude_and_erase_are_replayed_in_document_coordinates(){
    let doc=Document::new(262,53,Depth::Sixteen).unwrap();
    let mark=|target,add,x:f32|Arc::new(Mark{radius:4.,target,add,points:vec![[x,10.],[x,34.]]});
    let mut edit=Edit::default();edit.o.area=Area::Custom;
    edit.marks=vec![mark(false,true,32.5),mark(false,false,35.5),mark(true,true,128.5),mark(true,false,131.5)];
    let (target,allowed)=worker::masks(&doc,&edit,[1.;2],32<<20,&Work::standalone()).unwrap();
    assert_eq!(target.value(126,14),65535);assert_eq!(target.value(129,14),0);
    assert_eq!(allowed.value(30,15),65535);assert_eq!(allowed.value(33,15),0);
    assert_eq!(allowed.value(125,14),0);
}
#[test]
fn proxy_thumbnail_does_not_modify_project_and_retains_a_visible_selection(){
    let mut doc=Document::new(256,48,Depth::Sixteen).unwrap();
    for y in 0..48{
        for x in [0,128]{doc.active_mut().pixels.row_mut(x,y,256).fill([3271,6090,11874,65535]);}
    }
    for y in 11..27{doc.active_mut().pixels.row_mut(110,y,256)[..13].fill([38902,4712,442,65535]);}
    doc.selection=Some(Selection::rectangle(doc.dimensions(),[110,11],[123,27]));
    let original=doc.active_layer().pixels.clone();
    let preview=worker::preview(&doc,Edit::default(),None,128,None,64<<20,&Work::standalone()).unwrap();
    assert!(preview.result.is_some(),"{}",preview.warning);
    assert_eq!(preview.original.size,[128,24]);assert!(preview.donors>preview.filled&&preview.filled>0);
    assert!(doc.active_layer().pixels.same(&original));
}
#[test]
fn draft_history_keeps_brush_marks_when_adjustment_sliders_coalesce(){
    let mut history=History{undo:VecDeque::new(),redo:vec![],recent:None,edit:Edit::default()};
    let mut next=Edit::default();next.marks.push(Arc::new(Mark{radius:5.,add:true,target:true,points:vec![[3.,7.]]}));
    history.push(next.clone(),None);next.o.margin=105;history.push(next.clone(),Some(1.));
    next.o.margin=212;history.push(next,Some(1.2));
    assert!(history.step(false));assert_eq!(history.edit.o.margin,96);assert_eq!(history.edit.marks.len(),1);
    assert!(history.step(false));assert!(history.edit.marks.is_empty());
    assert!(history.step(true));assert!(history.step(true));assert_eq!(history.edit.o.margin,212);
}
