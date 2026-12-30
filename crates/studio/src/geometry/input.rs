use super::*;

fn visible(doc:&Document,l:&canvas::Layer,x:u32,y:u32)->u16{
    if !l.visible{return 0;}
    let a=canvas::mul(l.opacity,l.fill_opacity);
    canvas::mul(a,canvas::vector_mask::weight(doc,l,x,y))
}
fn alpha(doc:&Document,l:&canvas::Layer,x:u32,y:u32)->u16{
    if l.group{return 0;}
    let a=l.pixels.pixel(x,y)[3];
    if a==0{return 0;}
    doc.ancestors(l.id).fold(canvas::mul(a,visible(doc,l,x,y)),|a,g|canvas::mul(a,visible(doc,g,x,y)))
}
pub(super) fn hit_layer(doc:&Document,p:tx::Pt,opts:Settings)->Option<u64>{
    if p[0]<0.||p[1]<0.||p[0]>=doc.width as f64||p[1]>=doc.height as f64{return None;}
    let [x,y]=p.map(|v|v as u32);
    let threshold=opts.threshold.max(1) as u16*257;
    for (i,l) in doc.layers.iter().enumerate().rev(){
        if !opts.locked&&(l.locked||l.lock_position||doc.ancestors(l.id).any(|g|g.locked||g.lock_position)){
            continue;
        }
        let mut a=alpha(doc,l,x,y);
        if l.clip{
            let Some(base)=doc.layers[..i].iter().rev().find(|b|b.parent==l.parent&&!b.clip)else{continue;};
            let mask=if base.group{
                doc.layers.iter().filter(|leaf|doc.inside(leaf.id,base.id))
                    .fold(0u16,|acc,n|acc.saturating_add(canvas::mul(!acc,alpha(doc,n,x,y))))
            }else{alpha(doc,base,x,y)};
            a=canvas::mul(a,mask);
        }
        if a>=threshold{return Some(if opts.group{doc.ancestors(l.id).last().map_or(l.id,|g|g.id)}else{l.id});}
    }
    None
}

impl Desk{
    pub(super) fn transform_modifiers(&self)->Modifiers{
        let mods=self.raw.modifiers;
        Modifiers{center:mods.alt,constrain:mods.shift,skew:mods.ctrl||mods.command,
            lock:self.geometry.settings.linked,show_pivot:self.geometry.settings.pivot,compact:false}
    }
    pub fn geometry_pointer(&mut self,p:Pointer,screen:Pos2)->bool{
        let owner=(p.source,p.id);
        let at=pt(self.view.document(screen));
        let end=matches!(p.phase,Phase::Cancel|Phase::Leave);
        let modifiers=self.transform_modifiers();
        if let Some(b)=&mut self.geometry.begin{
            if b.movement.is_none(){
                b.enqueue(p,screen);
            }else if let Some(m)=&mut b.movement&&m.owner==owner{
                if end{self.geometry.begin=None;}
                else if p.phase!=Phase::Hover{
                    m.current=at;
                    if p.phase==Phase::Up{m.up=true;}
                }
            }
            return true;
        }
        if self.geometry.session.as_ref().is_some_and(|s|s.drag.is_some()&&!s.committing){
            if end&&!self.geometry.session.as_ref().and_then(|s|s.drag.as_ref()).is_some_and(|drag|drag.owns(p)){return true;}
            if let Some(mut session)=self.geometry.session.take(){
                let commit=self.drag_pointer(&mut session,p,at,screen);
                self.geometry.session=Some(session);
                if end{self.geometry_interrupt();}else if commit{self.transform_accept();}
                self.context.request_repaint();
            }
            return true;
        }
        let settings=self.geometry.settings;
        let compact=self.creative_active();
        let Some(s)=self.geometry.session.as_mut()else{
            if self.input.extra!=Some(264)||p.phase!=Phase::Down{return false;}
            if !self.selection_finish(){return true;}
            self.finish_ink();
            if (settings.auto^modifiers.skew)&&self.editor.doc().selection.is_none(){
                let Some(layer)=hit_layer(self.editor.doc(),at,settings)else{
                    self.message="当前位置没有可选择的图层".into();return true;
                };
                if self.editor.doc().active!=layer{
                    self.dock.clear_layer_state();self.editor.activate(layer);
                }
            }
            if self.editor.doc().active_layer().locked||self.editor.doc().active_layer().lock_position{
                self.message="当前图层位置已锁定".into();return true;
            }
            self.start_transform(264,Some(Motion{owner,origin:at,current:at,up:false}));
            return true;
        };
        if s.committing{return true;}
        let radius=match p.source{
            Source::Finger=>23.,Source::Pen|Source::Eraser=>13.,Source::Mouse=>9.,
        }/self.view.zoom as f64;
        if p.phase!=Phase::Down{return true;}
        if p.buttons&2!=0{
            if s.frame.mode==Mode::Puppet{
                if compact&&s.strip.pin_lock(){return true;}
                if let Some(i)=frame::nearest(s.frame.pins.iter().map(|v|v.target),at,radius){
                    let previous=s.frame.clone();
                    s.frame.pins.remove(i);s.selected=None;s.remember(previous);s.changed(self.now);
                }
            }else{s.comparison=!s.comparison;}
            return true;
        }
        let before=s.frame.clone();
        let modifiers=s.strip.modifiers(compact,s.frame.mode,s.options.scope,modifiers);
        let hit=s.frame.hit(at,radius,modifiers);
        // Adding an anchor changes the solver even if the pen is lifted at
        // the same position as where it landed.
        if before!=s.frame{s.changed(self.now);}
        if s.last_click.take().is_some_and(|(q,t)|q.distance(screen)<6.&&self.now-t<0.34)
            &&hit==Handle::Translate{
            self.transform_accept();return true;
        }
        s.comparison=false;
        s.last_click=Some((screen,self.now));
        s.selected=match hit{Handle::Pin(i)|Handle::Node(i)|Handle::Corner(i)=>Some(i),_=>None};
        s.drag=Some(Drag{owner,original:before,base:s.frame.clone(),handle:hit,origin:at,last:at,second:None});
        self.context.request_repaint();true
    }
    pub fn transform_key(&mut self,key:&str,repeat:bool,m:egui::Modifiers)->bool{
        if matches!(key,"Enter"|"NumpadEnter")&&!repeat&&self.geometry.active(){return self.transform_accept();}
        let compact=self.creative_active();
        let Some(s)=&mut self.geometry.session else{return false;};
        if s.committing||s.drag.is_some(){return false;}
        let before=s.frame.clone();
        match key{
            "Backspace"|"Delete" if s.frame.mode==Mode::Puppet=>{
                if compact&&s.strip.pin_lock(){return true;}
                if let Some(i)=s.selected.take().filter(|&i|i<s.frame.pins.len()){s.frame.pins.remove(i);}
                else{s.frame.pins.pop();}
            }
            "ArrowUp"|"ArrowLeft"|"ArrowDown"|"ArrowRight"=>{
                let delta=match key{"ArrowUp"=>[0.,-1.],"ArrowLeft"=>[-1.,0.],"ArrowDown"=>[0.,1.],_=>[1.,0.]};
                let delta=tx::scale(delta,if m.shift{10.}else if m.alt{0.1}else{1.});
                if let Some(i)=s.selected{
                    let handle=match s.frame.mode{
                        Mode::Puppet if i<s.frame.pins.len()=>Handle::Pin(i),
                        Mode::Grid|Mode::Planes if i<s.frame.grid.source.len()=>Handle::Node(i),
                        Mode::Corner|Mode::Distort if i<4=>Handle::Corner(i),
                        _=>Handle::Translate,
                    };
                    s.frame=s.frame.drag(handle,[0.;2],delta,Modifiers::default());
                }else{s.frame.translate(delta);}
            }
            _=>return false,
        }
        s.remember(before);s.changed(self.now);self.context.request_repaint();true
    }
}
