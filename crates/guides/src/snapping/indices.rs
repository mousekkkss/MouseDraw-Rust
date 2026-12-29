//! Typed geometry only. Names, URLs and text contents never enter snap targets.
use super::*;
use mousedraw_canvas::{Layer,effect};
use serde::de::{Deserializer,Error,SeqAccess,Visitor};
use std::{fmt,marker::PhantomData};

struct Limited<T,const N:usize>(Vec<T>);
impl<'de,T:Deserialize<'de>,const N:usize> Deserialize<'de> for Limited<T,N>{
    fn deserialize<D:Deserializer<'de>>(deserializer:D)->std::result::Result<Self,D::Error>{
        struct Rows<T,const N:usize>(PhantomData<T>);
        impl<'de,T:Deserialize<'de>,const N:usize> Visitor<'de> for Rows<T,N>{
            type Value=Limited<T,N>;
            fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{write!(f,"a list of up to {N} geometry records")}
            fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->std::result::Result<Self::Value,A::Error>{
                let mut list=Vec::new();
                while let Some(v)=seq.next_element()?{
                    if list.len()==N{return Err(A::Error::custom(BIG));}
                    list.push(v);
                }
                Ok(Limited(list))
            }
        }
        deserializer.deserialize_seq(Rows::<T,N>(PhantomData))
    }
}
#[derive(Deserialize)]
struct BoxRecord{x:f64,y:f64,w:f64,h:f64,#[serde(default)]hidden:bool}
impl BoxRecord{
    fn bounds(self)->Option<Bounds>{
        if self.hidden||self.w<=0.||self.h<=0.{return None;}
        Some(Bounds::new(Point::new(self.x,self.y),Point::new(self.x+self.w,self.y+self.h)))
    }
}
#[derive(Deserialize)]
struct Slices{items:Limited<BoxRecord,512>,visible:Option<bool>}
#[derive(Deserialize)]
struct Extras{artboards:Option<Limited<BoxRecord,128>>,slices:Option<Slices>}
#[derive(Deserialize)]
struct Envelope{extra:Extras}
#[derive(Deserialize)]
struct Pose{x:f64,y:f64,matrix:Option<[f64;4]>}
#[derive(Deserialize)]
struct NativeRow{text:Pose}
#[derive(Deserialize)]
struct Geometry{frame:[f64;4],baselines:Limited<[[f64;2];2],4096>}
impl Targets{
    pub(super) fn pages(&mut self,d:&Document){
        let Some(data)=d.metadata.get(ROOT)else{return;};
        if data.len()>mousedraw_paths::DIRECTORY_LIMIT||!data.contains("artboards")&&!data.contains("slices"){return;}
        let Ok(Envelope{extra})=serde_json::from_str(data)else{return;};
        if let Some(list)=extra.artboards{
            for b in list.0.into_iter().filter_map(BoxRecord::bounds){self.add(b,Anchor::Artboard,0);}
        }
        if let Some(s)=extra.slices&&s.visible!=Some(false){
            for b in s.items.0.into_iter().filter_map(BoxRecord::bounds){self.add(b,Anchor::Slice,0);}
        }
    }
    pub(super) fn text_targets(&mut self,l:&Layer)->Option<()>{
        let metrics=l.metadata.get("mousedraw.text.metrics.v1")?;
        if metrics.len()>512*1024{return None;}
        let pose=if let Some(s)=l.metadata.get(effect::TEXT){
            if s.len()>4<<20{return None;}
            serde_json::from_str::<Pose>(s).ok()?
        }else{
            let s=l.metadata.get(effect::OLD_ROW)?;
            if s.len()>4<<20{return None;}
            serde_json::from_str::<NativeRow>(s).ok()?.text
        };
        let data:Geometry=serde_json::from_str(metrics).ok()?;
        let [a,b,c,d]=pose.matrix.unwrap_or([1.,0.,0.,1.]);
        let map=|[x,y]:[f64;2]|Point::new(pose.x+x*a+y*c,pose.y+x*b+y*d);
        let [x,y,w,h]=data.frame;
        if w<0.||h<0.||(a*d-b*c).abs()<1e-10{return None;}
        let corners=[[x,y],[x+w,y],[x+w,y+h],[x,y+h]].map(map);
        if !corners.iter().all(|p|p.valid()){return None;}
        let mut bounds=Bounds::new(corners[0],corners[1]);
        bounds.include(corners[2]);bounds.include(corners[3]);
        self.add(bounds,Anchor::Text,l.id);
        for pair in data.baselines.0{
            let [p,q]=pair.map(map);
            if !p.valid()||!q.valid()||(p-q).norm()<1e-6{continue;}
            let axis=if (p.x-q.x).abs()<=1e-5{Axis::X}
                else if (p.y-q.y).abs()<=1e-5{Axis::Y}
                else{continue;};
            let list=&mut self.axes[axis.index()].stops;
            if list.len()>=24576{continue;}
            let item=Item{owner:l.id,kind:Anchor::Baseline,b:Bounds::new(p,q)};
            list.push(Stop{at:axis.coord(p),item,center:false});
        }
        Some(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    fn setup()->Document{Document::new(700,400,Depth::Sixteen).unwrap()}
    #[test]
    fn hidden_artboards_and_unrelated_fields_are_ignored(){
        let mut doc=setup();
        doc.metadata.insert(ROOT.into(),json!({"extra":{
            "artboards":[{"x":10,"y":23,"w":90,"h":74},{"x":55,"y":45,"w":10,"h":6,"hidden":true}],
            "slices":{"visible":true,"items":[{"x":190,"y":55,"w":88,"h":43,"label":"unused"}]}
        }}).to_string().into());
        let t=Targets::collect(&doc,&Context::standalone()).unwrap();
        assert_eq!(t.items.iter().filter(|v|v.kind==Anchor::Artboard).count(),1);
        let book=Book::default();
        let mut opts=Snap{artboards:true,..Default::default()};
        let q=Point::new(189.,24.);
        assert_eq!(t.snap_point(q,None,&book,&opts,0.5).point,Point::new(189.,23.));
        opts.slices=true;
        assert_eq!(t.snap_point(q,None,&book,&opts,0.5).point,Point::new(190.,23.));
    }
    fn letters(id:u64,x:f64,y:f64,transform:[f64;4])->Layer{
        let mut layer=Layer::empty(id,"文字");
        layer.metadata.insert(effect::TEXT.into(),json!({"x":x,"y":y,"matrix":transform}).to_string().into());
        layer.metadata.insert("mousedraw.text.metrics.v1".into(),json!({
            "frame":[0,0,80,80],"baselines":[[[0,11],[60,11]],[[0,45],[66,45]]]
        }).to_string().into());
        layer
    }
    #[test]
    fn shifted_baselines_align_without_snapping_rotated_glyphs_to_fake_axes(){
        let mut t=Targets::default();
        t.text_targets(&letters(11,18.,10.,[1.,0.,0.,1.])).unwrap();
        t.text_targets(&letters(12,225.,173.,[1.,0.,0.,1.])).unwrap();
        t.text_targets(&letters(13,315.,170.,[0.5,0.5,-0.5,0.5])).unwrap();
        t.sort();
        assert_eq!(t.axes[1].stops.iter().filter(|s|s.item.kind==Anchor::Baseline).count(),4);
        let opts=Snap::default();
        let book=Book::default();
        let point=t.snap_point(Point::new(99.,186.),None,&book,&opts,0.5);
        assert_eq!(point.point.y,184.);
        assert_eq!(point.rails[1].unwrap().kind,Anchor::Baseline);
        let moving=Bounds::new(Point::new(25.,140.),Point::new(105.,220.));
        let hit=t.align(moving,11,&book,&opts,0.5);
        assert_eq!(hit.point.y,139.);
        assert_eq!(hit.rails[1].unwrap().kind,Anchor::Baseline);
    }
}
