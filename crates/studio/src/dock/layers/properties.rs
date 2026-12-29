
use super::*;

impl LayerPanel{
    /// Apply a common value (the inverse of the active row for a toggle).
    /// Validate the complete set before changing any descriptor. A mask
    /// switch or clipping operation always belongs to its specific row.
    pub(super) fn patch(&self,desk:&mut Desk,action:Action)->Result<(),String>{
        let doc=desk.editor.doc();
        let active=doc.active_layer();
        let single=matches!(action,Action::Mask|Action::Clip);
        let tag=matches!(action,Action::Tag(_));
        let check=|r:&Layer|r.id==active.id||(!single&&self.selected.contains(&r.id));
        let toggle=match action{
            Action::Lock=>!active.locked,Action::Alpha=>!active.alpha_lock,
            Action::Pixels=>!active.lock_pixels,Action::Position=>!active.lock_position,
            Action::Clip=>!active.clip,Action::Mask=>!active.mask_enabled,_=>false,
        };
        if matches!(action,Action::Mask)&&active.mask.is_none(){return Err("当前层没有蒙版".into());}
        if matches!(action,Action::Clip)&&toggle&&!doc.layers.iter().take_while(|l|l.id!=active.id)
            .any(|l|l.parent==active.parent&&!l.clip){return Err("请在下方保留一个可剪贴的基底图层".into());}
        let mut ids=HashSet::new();
        let mut changed=false;
        for l in doc.layers.iter().filter(|l|check(l)){
            if !tag{
                if l.locked&&!matches!(action,Action::Lock){return Err("所选图层包含已锁定的项目".into());}
                if l.parent.is_some()&&doc.ancestors(l.id).any(|p|p.locked){return Err("所属图层组已锁定".into());}
            }
            changed|=match action{
                Action::Mode(blend)=>l.blend!=blend||l.passthrough,
                Action::Tag(n)=>l.tag!=n,Action::Amount(true,n)=>l.fill_opacity!=n,
                Action::Amount(false,n)=>l.opacity!=n,_=>true,
            };
            ids.insert(l.id);
        }
        if !changed{return Ok(());}
        let title=match action{
            Action::Alpha=>"锁定透明像素",Action::Pixels=>"锁定图像像素",Action::Position=>"锁定位置",
            Action::Lock=>"锁定图层",Action::Tag(_)=>"颜色标记",Action::Clip=>"剪贴蒙版",
            Action::Mask=>"切换蒙版",Action::Mode(_)=>"混合模式",Action::Amount(true,_)=>"填充不透明度",
            _=>"图层不透明度",
        };
        desk.editor.edit(title,|d|{
            for l in d.layers.iter_mut().filter(|l|ids.contains(&l.id)){
                match action{
                    Action::Alpha=>l.alpha_lock=toggle,Action::Pixels=>l.lock_pixels=toggle,
                    Action::Position=>l.lock_position=toggle,Action::Lock=>l.locked=toggle,
                    Action::Tag(value)=>l.tag=value,Action::Clip=>l.clip=toggle,Action::Mask=>l.mask_enabled=toggle,
                    Action::Mode(blend)=>{l.blend=blend;l.passthrough=false;}
                    Action::Amount(true,value)=>l.fill_opacity=value,
                    Action::Amount(false,value)=>l.opacity=value,
                    _=>unreachable!(),
                }
            }
            Ok(())
        })
    }
    pub(super) fn locks(&mut self,ui:&Ui,desk:&mut Desk,r:Rect,c:Chrome,l:&Layer){
        let toggles=[
            (Action::Alpha,"锁定透明像素",Icon::Grid2X2,l.alpha_lock),
            (Action::Pixels,"锁定图像像素",Icon::Paintbrush,l.lock_pixels),
            (Action::Position,"锁定位置",Icon::Move,l.lock_position),
            (Action::Lock,"锁定图层",if l.locked{Icon::Lock}else{Icon::LockOpen},l.locked),
            (Action::Clip,"剪贴到下方图层",Icon::CornerDownRight,l.clip),
            (Action::Mask,"启用蒙版",Icon::CircleDot,l.mask_enabled),
        ];
        let n=if l.mask.is_some(){6}else{5};
        let width=(r.width()/n as f32).clamp(1.,23.);
        for (i,(action,name,sym,active)) in toggles.into_iter().take(n).enumerate(){
            let at=cell(r.left()+width*i as f32,r.top(),width,r.height());
            if c.icon(ui,at,name,sym,width.min(13.),active).clicked(){self.run(desk,action);}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn locks_and_opacity_apply_one_value_to_the_set_as_one_undo(){
        let mut d=Desk::new(Default::default(),false,None);
        d.editor.add_layer().unwrap();d.editor.add_layer().unwrap();
        d.editor.edit("mixed",|d|{d.layers[0].lock_pixels=true;Ok(())}).unwrap();
        let mut p=LayerPanel::default();
        p.replace_selection(d.editor.doc(),&[1,3]);
        p.run(&mut d,Action::Pixels);
        assert!(d.editor.doc().layers[0].lock_pixels&&d.editor.doc().layers[2].lock_pixels);
        assert!(!d.editor.doc().layers[1].lock_pixels);
        assert!(d.editor.undo());
        assert!(!d.editor.doc().layers[2].lock_pixels);
        p.run(&mut d,Action::Amount(false,40123));
        p.run(&mut d,Action::Tag(11));
        p.run(&mut d,Action::Position);
        for i in [0,2]{
            let l=&d.editor.doc().layers[i];
            assert_eq!(l.opacity,40123);
            assert!(l.lock_position);assert_eq!(l.tag,11);
        }
        assert!(d.editor.undo());
        assert!(d.editor.doc().layers.iter().all(|l|!l.lock_position));
        d.editor.edit("lock",|d|{d.layers[0].locked=true;Ok(())}).unwrap();
        let revision=d.editor.revision();
        p.run(&mut d,Action::Amount(false,999));
        assert_eq!(d.editor.revision(),revision);
        assert_eq!(d.editor.doc().active_layer().opacity,40123);
    }
    #[test]
    fn locked_parent_guards_even_an_unlocked_child(){
        let mut d=Desk::new(Default::default(),false,None);
        d.editor.add_layer().unwrap();d.editor.group_layers(&[1,2]).unwrap();
        d.editor.edit("lock",|d|{d.active_mut().locked=true;Ok(())}).unwrap();
        assert!(d.editor.activate(1));
        let mut p=LayerPanel::default();
        let rev=d.editor.revision();
        p.run(&mut d,Action::Alpha);
        assert_eq!(d.editor.revision(),rev);
        assert!(!d.editor.doc().active_layer().alpha_lock);
    }
}
