//! Parameters are prepared lazily. Mesh expansion and potentially large point
//! arrays stay off the render thread and are discarded if publication fails.
use super::*;
use crate::geometry::{frame::{Frame,Mode},page::model::{Kind,Model}};
use mousedraw_edits::{crop,seams,geometry::Kernel,transform::{Options,Scope}};
use mousedraw_selection as s;

fn method(k:Kernel)->&'static str{
    match k{Kernel::Nearest=>"pixel",Kernel::Linear=>"linear",Kernel::Cubic=>"cubic",Kernel::Area=>"area",Kernel::Lanczos=>"lanczos"}
}
fn mode(m:s::Mode)->&'static str{
    match m{s::Mode::Replace=>"replace",s::Mode::Add=>"add",s::Mode::Subtract=>"subtract",s::Mode::Intersect=>"intersect"}
}
fn target(d:&Document,source:s::Source,v:&mut Value)->Result<()>{
    match source{
        s::Source::Layer(id)|s::Source::Mask(id)=>{
            if id!=d.active{
                let row=d.layer(id).ok_or("缺少选区来源图层")?;
                if d.layers.iter().filter(|l|l.name==row.name&&l.group==row.group).count()!=1{
                    return Err("选区来源存在同名图层，未录制这一步".into());
                }
                v["target"]=json!({"name":row.name,"group":row.group,"unique":true});
            }
        }
        s::Source::Channel(index)=>{
            let channels=s::channels(d)?;
            let channel=channels.iter().find(|c|c.plane==index).ok_or("通道已失效")?;
            if channels.iter().filter(|c|c.name==channel.name).count()!=1{return Err("选区来源存在同名通道，未录制这一步".into());}
            v["name"]=channel.name.clone().into();
            v["unique"]=true.into();
        }
        _=>{}
    }
    Ok(())
}
impl Desk{
    pub(crate) fn action_bucket(&self,req:&mousedraw_edits::bucket::Request)->Option<ActionParam>{
        self.parameter(||{
            let req=req.clone();
            Candidate::Deferred(Box::new(move|ctx,bytes|{
                if req.points.len().saturating_mul(600)>bytes{return Err("填充路径超过动作预算".into());}
                let op=json!({"kind":"bucket","request":req});
                ctx.checkpoint()?;
                Ok(Step::new(req.options.mode.name(),op))
            }))
        })
    }
    pub(crate) fn action_source(&self,input:s::Input,how:s::Mode)->Option<ActionParam>{
        self.parameter(||{
            let doc=self.editor.doc().clone();
            Candidate::Deferred(Box::new(move|_,_|{
                let source=match input.source{
                    s::Source::Merged|s::Source::Visible=>"component",s::Source::Layer(_)=>"layer",
                    s::Source::Mask(_)=>"mask",s::Source::Channel(_)=>"stored",s::Source::Selection=>"current",
                };
                let component=match input.component{s::Component::Red=>0,s::Component::Green=>1,s::Component::Blue=>2,
                    s::Component::Alpha=>3,_=>-1};
                let mut op=json!({"kind":"selection","source":source,"component":component,"mode":mode(how),
                    "associated":true,"inverse":input.invert,"visible":input.source==s::Source::Visible});
                target(&doc,input.source,&mut op)?;
                Ok(Step::new("载入选区",op))
            }))
        })
    }
    pub(crate) fn action_save_selection(&self,dest:Option<s::Source>,name:&str,how:s::Mode)->Option<ActionParam>{
        self.parameter(||{
            let doc=self.editor.doc().clone();
            let mut op=json!({"kind":"saveSelection","name":name,"mode":mode(how),
                "layerMask":matches!(dest,Some(s::Source::Mask(_))),"replace":matches!(dest,Some(s::Source::Channel(_)))});
            Candidate::Deferred(Box::new(move|_,_|{
                if let Some(source)=dest{target(&doc,source,&mut op)?;}
                Ok(Step::new("存储选区",op))
            }))
        })
    }
    pub(crate) fn action_scaling(&self,label:&'static str,state:&seams::State,setup:&seams::Setup)->Option<ActionParam>{
        self.parameter(||{
            let q=state.clone();
            let target_mask=setup.mask;
            let channel=setup.choices.iter().find(|(src,_)|matches!(src,seams::Guard::Channel(_))&&*src==q.guard.source).map(|(_,name)|name.clone());
            Candidate::Deferred(Box::new(move|ctx,bytes|{
                let count=q.guard.marks.iter().map(|m|m.points.len()).sum::<usize>();
                if count.saturating_mul(600)>bytes{return Err("保护笔迹超过动作预算，已跳过缩放步骤".into());}
                let v=json!({"kind":"scaleContent","settings":q,"targetMask":target_mask,"channel":channel});
                ctx.checkpoint()?;
                Ok(Step::new(label,v))
            }))
        })
    }
    pub(crate) fn action_transform(&self,label:&'static str,f:&Frame,opt:Options)->Option<ActionParam>{
        self.parameter(||{
            let frame=f.clone();
            Candidate::Deferred(Box::new(move|ctx,bytes|{
                let mut v=json!({"kind":"matrix","copy":opt.copy,"method":method(opt.kernel),
                    "targetMask":opt.scope==Scope::Mask,"selectionOnly":opt.scope==Scope::Selection});
                match frame.mode{
                    Mode::Free if !frame.carried()=>{
                        let a=frame.affine;
                        v["kind"]="transform".into();
                        v["params"]=json!({"x":a.shift[0],"y":a.shift[1],"angle":a.turn,"shear":a.shear,
                            "sx":a.size[0],"sy":a.size[1],"pivotX":a.pivot[0],"pivotY":a.pivot[1]});
                    }
                    Mode::Corner if !frame.carried()=>{
                        v["bounds"]=json!(frame.rect);
                        v["quad"]=json!(frame.corners);
                    }
                    _=>{
                        let mesh=frame.mesh()?;
                        if mesh.destination.len().saturating_mul(192)>bytes{return Err("变形网格超过录制预算".into());}
                        ctx.checkpoint()?;
                        v["bounds"]=json!(frame.source_rect());
                        v["mesh"]=json!({"columns":mesh.columns,"rows":mesh.rows,"points":mesh.destination});
                    }
                }
                Ok(Step::new(label,v))
            }))
        })
    }
    pub(crate) fn action_frame(&self,m:Model,f:crop::Frame)->Option<ActionParam>{
        self.action_parameter(m.kind.label(),||{
            let [w,h]=f.output.map(f64::from);
            let method=method(f.kernel);
            if m.kind==Kind::Resize{
                let percent=m.unit==4;
                return json!({"kind":"resize","mode":if percent{"percent"}else{"scale"},"frame":true,"method":method,
                    "width":if percent{100.*w/m.size[0]}else{w},"height":if percent{100.*h/m.size[1]}else{h},
                    "dpi":f.dpi,"erase":!f.retain});
            }
            if m.kind==Kind::Trim{
                let t=m.trim;
                let base=match t.reference{crop::Reference::Transparent=>"transparent",crop::Reference::First=>"topLeft",crop::Reference::Last=>"bottomRight"};
                return json!({"kind":"trim","erase":!f.retain,"options":{"base":base,"threshold":t.threshold,
                    "current":t.current,"sides":t.sides,"padding":t.padding}});
            }
            let [x,y,r,b]=m.rect;
            let (mut width,mut height)=(r-x,b-y);
            let mut anchor=None;
            if m.kind==Kind::Canvas&&let Some([u,v])=m.anchor{
                anchor=Some((2.*u+6.*v).round() as u8);
                if m.relative{width-=m.size[0];height-=m.size[1];}
            }
            let kind=match m.kind{Kind::Perspective=>"perspective",Kind::Level=>"straighten",Kind::Canvas=>"canvas",_=>"crop"};
            let background=if f.extension.is_none(){"transparent"}else{match m.tint{1=>"white",2=>"black",3=>"fg",4=>"bg",_=>"custom"}};
            let mut op=json!({"kind":"crop","mode":kind,"method":method,"rect":{"x":x,"y":y,"w":width,"h":height},
                "anchor":anchor,"relative":m.relative,"angle":m.angle,"erase":!f.retain,"dpi":f.dpi,"background":background,
                "rgba16":f.extension,"flattenText":f.flatten_text});
            if m.kind==Kind::Perspective{
                op["quad"]=json!(f.source.map(|[x,y]|json!({"x":x,"y":y})));
            }
            if m.kind!=Kind::Canvas&&(m.output.is_some()||m.kind==Kind::Perspective){op["size"]=json!(f.output);}
            op
        })
    }
    pub(crate) fn action_region(&self,label:&'static str,shape:&s::Shape,how:s::Mode,aa:bool,feather:f32)->Option<ActionParam>{
        if matches!(shape,s::Shape::Polygon(p) if p.len()>8192){return None;}
        self.parameter(||{
            let shape=shape.clone();
            Candidate::Deferred(Box::new(move|ctx,_|{
                let (kind,points,radius)=match shape{
                    s::Shape::Rect{a,b,radius}=>("rect",vec![a,b],radius),
                    s::Shape::Ellipse{a,b}=>("ellipse",vec![a,b],0.),
                    s::Shape::Polygon(p)=>("polygon",p,0.),
                };
                let mut op=json!({"kind":"region","shape":kind,"mode":mode(how),"antialias":aa,"feather":feather,"radius":radius});
                op["points"]=Value::Array(points.into_iter().map(|[x,y]|json!({"x":x,"y":y})).collect());
                ctx.checkpoint()?;
                Ok(Step::new(label,op))
            }))
        })
    }
    pub(crate) fn action_morph(&self,label:&str,kind:s::Modify,n:f32,keep:bool,corner:s::Corner)->Option<ActionParam>{
        self.action_parameter(label,||{
            let how=match kind{s::Modify::Border=>"border",s::Modify::Expand=>"expand",s::Modify::Contract=>"contract",
                s::Modify::Feather=>"feather",s::Modify::Smooth=>"smooth"};
            json!({"kind":"modify","mode":how,"amount":n,"keep":keep,"corner":if corner==s::Corner::Round{"round"}else{"sharp"}})
        })
    }
    pub(crate) fn action_move_selection(&self,t:s::Transform,centered:bool)->Option<ActionParam>{
        self.action_parameter("变换选区",||json!({"kind":"moveSelection","center":t.center,"centered":centered,
            "x":t.offset[0],"y":t.offset[1],"sx":t.scale[0],"sy":t.scale[1],"angle":t.radians.to_degrees()}))
    }
    pub(crate) fn action_match(&self,label:&str,m:s::Match)->Option<ActionParam>{
        if !matches!(m.source,s::Source::Merged|s::Source::Visible|s::Source::Layer(_)){return None;}
        self.action_parameter(label,||json!({"kind":"match","connected":m.contiguous,"tolerance":m.tolerance,
            "all":!matches!(m.source,s::Source::Layer(_)),"visible":m.source==s::Source::Visible,
            "diagonal":m.diagonal,"sampleRadius":m.sample_radius,"antialias":m.antialias,"gap":m.gap}))
    }
}
