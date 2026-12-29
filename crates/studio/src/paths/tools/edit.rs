use super::*;

fn split(v:&mut Vector,i:usize,j:usize)->Result<(),String>{
    let c=&mut v.items[i];
    if c.closed{
        c.nodes.rotate_left(j);c.nodes.push(c.nodes[0]);c.closed=false;c.shape=None;c.filled=false;c.stroked=true;
    }else{
        if j==0||j+1>=c.nodes.len(){return Err("请选择线条内部的控制点".into());}
        c.shape=None;
        let mut b=c.clone();b.nodes.drain(..j);c.nodes.truncate(j+1);
        v.push(b)?;
    }
    Ok(())
}
fn connect(v:&mut Vector,i:usize,at:Point,radius:f64)->Result<(),String>{
    let first=&v.items[i];
    if first.closed{return Err("请选择开放线条".into());}
    let ends=|c:&Curve|[c.nodes[0].at,c.nodes.last().unwrap().at];
    let [a,b]=ends(first);
    let rev=(at-a).norm()<(at-b).norm();
    let selected=if rev{a}else{b};
    let mut best=None;let mut dist=radius;
    for (index,other) in v.items.iter().enumerate(){
        if i==index||other.closed{continue;}
        for (side,p) in ends(other).into_iter().enumerate(){
            let gap=(selected-p).norm();
            if gap<=dist{best=Some((index,side==1));dist=gap;}
        }
    }
    let Some((index,reverse))=best else{return Err("附近没有可连接的端点，请增大连接距离".into());};
    let mut other=v.items.remove(index);
    let c=&mut v.items[i-usize::from(index<i)];
    if rev{c.reverse();}
    if reverse{other.reverse();}
    if dist<0.01{
        c.nodes.last_mut().unwrap().exit=other.nodes[0].exit;other.nodes.remove(0);
    }
    c.nodes.append(&mut other.nodes);c.shape=None;Ok(())
}

fn correct(v:&mut Vector,drag:&Drag,p:&Preferences,hit:Hit)->Result<(),String>{
    let i=hit.curve;let mut j=hit.node;
    let c=v.items.get_mut(i).ok_or("路径已变化")?;
    let delta=drag.end()-drag.start();
    let endpoint=if drag.shift{snap(drag.start(),drag.end())}else{drag.end()};
    let action=drag.action.unwrap_or(Action::Move);
    if hit.part==Handle::Edge&&matches!(action,Action::Insert|Action::Split|Action::Corner){
        if hit.t<1e-5||hit.t>1.-1e-5{return Err("请单击两锚点之间的路径".into());}
        j=c.insert(j,hit.t)?;
    }
    match action{
        Action::Move if hit.part==Handle::Edge=>{
            let n=c.nodes.len();let b=(j+1)%n;
            let amount=1./(3.*hit.t*(1.-hit.t)).max(0.1);
            c.nodes[j].exit=c.nodes[j].exit+delta*amount;
            c.nodes[b].enter=c.nodes[b].enter+delta*amount;
            c.nodes[j].smooth=false;c.nodes[b].smooth=false;c.shape=None;
        }
        Action::Move|Action::Insert=>{
            if action==Action::Insert&&hit.part!=Handle::Edge{return Err("请单击路径的线段".into());}
            let arm=if action==Action::Insert{Handle::Anchor}else{hit.part};
            let n=&mut c.nodes[j];
            let from=match arm{Handle::In=>n.enter,Handle::Out=>n.exit,_=>n.at};
            n.bend(arm,from+(endpoint-drag.start()),drag.alt);c.shape=None;
        }
        Action::Remove=>{
            if hit.part==Handle::Edge{return Err("请单击需要删除的锚点".into());}
            if c.nodes.len()<=2{v.items.remove(i);}else{c.nodes.remove(j);c.shape=None;}
        }
        Action::Corner=>{
            c.shape=None;let at=c.nodes[j].at;
            if delta.norm()>0.5{
                c.nodes[j]=Node{at,enter:at-delta,exit:at+delta,smooth:true};
            }else if c.nodes[j].smooth{c.nodes[j]=Node::at(at);}
            else{c.smooth_node(j);}
        }
        Action::Split=>split(v,i,j)?,
        Action::Connect=>connect(v,i,drag.start(),p.endpoint_distance)?,
        Action::Pinch=>{
            let n=c.nodes.len();
            for (k,node) in c.nodes.iter_mut().enumerate(){
                if p.lock_ends&&!c.closed&&(k==0||k==n-1){continue;}
                let ratio=(1.-(node.at-drag.start()).norm()/p.reach).clamp(0.,1.);
                node.shift(delta*(p.pinch*ratio*ratio*(3.-2.*ratio)));
            }
            c.shape=None;
        }
        Action::Simplify=>{
            let mut pts=c.flatten((p.tolerance*0.1).max(0.02),131072)?;
            if c.closed{pts.push(pts[0]);}
            let mut reduced=path::reduce(&pts,p.tolerance)?;
            if c.closed{reduced.pop();}
            if reduced.len()<if c.closed{3}else{2}{return Err("简化后控制点过少，请降低容差".into());}
            c.nodes=reduced.into_iter().map(Node::at).collect();
            c.shape=None;if p.fit_nodes{c.smooth();}
        }
        Action::Width|Action::Opacity=>{
            let change=if delta.y.abs()>=1.{-delta.y}else if drag.alt{-p.strength}else{p.strength};
            if action==Action::Width{c.width=(c.width+change).clamp(0.1,2400.);}
            else{c.opacity=(c.opacity+change*0.01).clamp(0.,1.);}
        }
        Action::Redraw=>{
            let points=drag.points.iter().map(point).collect::<Vec<_>>();
            let reduced=path::reduce(&points,p.tolerance)?;
            if reduced.len()<2{return Err("请拖动重绘路径".into());}
            c.nodes=reduced.into_iter().map(Node::at).collect();
            c.shape=None;if p.fit_nodes{c.smooth();}
        }
        Action::Erase=>{v.items.remove(i);}
    }
    Ok(())
}

impl Desk{
    pub(super) fn adjust_path(&mut self,drag:Drag)->Result<(),String>{
        let data=self.paths.source().ok_or("当前图层没有矢量线或工作路径")?;
        let n=data.items.len();
        let amount=(drag.end()-drag.start()).norm()*self.view.zoom as f64;
        if let Some(hit)=drag.hit{
            if hit.curve>=n{return Err("原路径已变化".into());}
            if drag.action.is_none(){
                if amount<2.&&drag.shift&&self.paths.chosen.remove(&hit.curve){return Ok(());}
                if !drag.shift&&!self.paths.chosen.contains(&hit.curve){self.paths.chosen.clear();}
                self.paths.chosen.insert(hit.curve);self.paths.node=None;
                if amount<2.{return Ok(());}
                let d=if drag.shift{snap(drag.start(),drag.end())}else{drag.end()};
                return self.transform_chosen(Affine::translate(d-drag.start()),drag.alt);
            }
            self.paths.chosen.clear();self.paths.chosen.insert(hit.curve);self.paths.node=Some(hit.node);
            if drag.action==Some(Action::Move)&&amount<0.75{return Ok(());}
            let prefs=self.paths.prefs.clone();let target=self.paths.current.clone();
            self.path_job("修正矢量线",move|d,w|{
                let mut v=operations::source(d,&target)?;
                correct(&mut v,&drag,&prefs,hit)?;
                operations::install(d,target,v,w)
            });
        }else{
            let box_=Bounds::new(drag.start(),drag.end());
            let mut selected=if drag.shift{self.paths.chosen.clone()}else{BTreeSet::new()};
            if amount>=2.{
                for (i,c) in data.items.iter().enumerate(){
                    if let Some(bound)=c.bounds()&&if self.paths.prefs.inside{
                        box_.contains(bound.min)&&box_.contains(bound.max)
                    }else{box_.intersects(bound)}{selected.insert(i);}
                }
            }
            self.paths.chosen=selected;self.paths.node=None;
        }
        Ok(())
    }
    pub(in crate::paths) fn transform_chosen(&mut self,m:Affine,copy:bool)->Result<(),String>{
        let selected=self.paths.chosen.clone();let target=self.paths.current.clone();
        if selected.is_empty(){return Err("请先选中一个或多个路径对象".into());}
        let scale_width=self.paths.prefs.scale_width;
        self.path_job(if copy{"复制路径对象"}else{"变换路径对象"},move|d,w|{
            let mut v=operations::source(d,&target)?;
            for i in selected{
                let c=v.items.get_mut(i).ok_or("原路径已变化")?;
                if copy{let mut duplicate=c.clone();duplicate.transform(m,scale_width)?;v.push(duplicate)?;}
                else{c.transform(m,scale_width)?;}
            }
            operations::install(d,target,v,w)
        });
        Ok(())
    }
}
