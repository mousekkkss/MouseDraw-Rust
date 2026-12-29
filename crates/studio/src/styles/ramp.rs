//! Translate a legacy stop list to the inline editor without discarding
//! exact endpoints. Merely opening the inspector does not rewrite metadata.
use super::*;
use mousedraw_fill::{Ink,Opacity,Ramp};
type Shared=Arc<serde_json::Value>;
fn read(step:&Step)->Result<Ramp,String>{
    let mut ramp=if let Some(source)=&step.ramp{
        serde_json::from_value((**source).clone()).map_err(|_|"无法读取当前渐变参数")?
    }else{
        let mut pair=Ramp::pair(step.color_words(false),step.color_words(true));
        pair.name="图层渐变".into();
        if let Some(stops)=&step.stops{
            pair.colors.clear();pair.opacity.clear();
            for (i,s)in stops.iter().enumerate(){
                let end=if i==0{step.rgb16}else if i+1==stops.len(){step.secondary16}else{None};
                let rgb=fx::words(&s.color,s.rgb16.or(end)).ok_or("渐变色标颜色无效")?;
                pair.colors.push(Ink::new(s.at,rgb));
                pair.opacity.push(Opacity::new(s.at,s.opacity));
            }
        }
        pair
    };
    ramp.validate()?;Ok(ramp)
}
fn write(step:&mut Step,mut ramp:Ramp,fg:[u16;3],bg:[u16;3])->Result<(),String>{
    ramp.resolve(fg,bg);ramp.validate()?;
    let first=ramp.colors.first().ok_or("缺少起始色")?.value();
    let last=ramp.colors.last().ok_or("缺少结束色")?.value();
    let value=serde_json::to_value(&ramp).map_err(|e|e.to_string())?;
    step.ramp=Some(Arc::new(value));step.stops=None;
    step.set_color(false,first);step.set_color(true,last);
    Ok(())
}
fn palette(d:&Desk)->[[u16;3];2]{[d.color,d.background].map(|c|c.map(|v|u16::from(v)*257))}
pub(super) fn freeze(step:&mut Step,d:&Desk)->Result<(),String>{
    let Some(source)=&step.ramp else{return Ok(())};
    let linked=source.get("colors").and_then(|v|v.as_array()).is_some_and(|colors|colors.iter().any(|v|v.get("link").is_some()));
    if linked{
        let [fg,bg]=palette(d);let r=read(step)?;write(step,r,fg,bg)?;
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct Editor{
    controls:crate::gradient::Inline,
    source:Option<Shared>,
    working:Option<Ramp>,
}
impl Editor{
    pub fn reset(&mut self){self.source=None;self.working=None;self.controls.reset();}
    fn body(&mut self,ui:&mut Ui,d:&Desk,step:&mut Step)->Result<(),String>{
        let same=matches!((&step.ramp,&self.source),(Some(a),Some(b))if Arc::ptr_eq(a,b));
        if !same||self.working.is_none(){
            if self.source.is_some()||step.ramp.is_some(){self.controls.reset();}
            self.working=Some(read(step)?);self.source=step.ramp.clone();
        }
        let working=self.working.as_mut().ok_or("渐变参数不可用")?;
        if self.controls.show(ui,d,working){
            let [fg,bg]=palette(d);
            write(step,working.clone(),fg,bg)?;
            self.source=step.ramp.clone();
        }
        Ok(())
    }
    pub fn show(&mut self,ui:&mut Ui,d:&Desk,step:&mut Step){
        if let Err(message)=self.body(ui,d,step){
            ui.colored_label(Chrome::from_visuals(ui.visuals()).accent,message);
        }
    }
    pub fn pair(&mut self,p:&mut Step){
        if let Ok(r)=read(p)&&let (Some(a),Some(b))=(r.colors.first(),r.colors.last()){
            p.set_color(false,a.value());p.set_color(true,b.value());
        }
        p.ramp=None;p.stops=None;self.reset();
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn legacy_endpoints_use_word_precision_and_read_only_does_not_promote(){
        let mut p=Step::new(Kind::GradientOverlay);
        let a=[12345,9766,30840];let b=[65535,44444,17923];
        p.set_color(false,a);p.set_color(true,b);
        p.stops=Some(vec![fx::Stop{color:p.color.clone(),at:0.,opacity:0.6,rgb16:None},
            fx::Stop{color:p.color2.clone(),at:1.,opacity:1.,rgb16:None}]);
        let before=p.clone();let mut r=read(&p).unwrap();
        assert_eq!(p,before);assert_eq!(r.colors[0].value(),a);assert_eq!(r.colors[1].value(),b);
        r.colors[0].stop.mid=0.31;r.opacity[0].stop.mid=0.79;
        write(&mut p,r,[0;3],[65535;3]).unwrap();
        let actual=read(&p).unwrap();
        assert_eq!(actual.colors[0].stop.mid,0.31);assert_eq!(actual.opacity[0].stop.mid,0.79);
        assert_eq!(actual.colors[0].value(),a);assert_eq!(p.color_words(true),b);
        assert_eq!(actual.opacity[0].opacity,0.6);
    }
    #[test]
    fn linked_stops_are_frozen_in_the_applied_layer(){
        let mut p=Step::new(Kind::GradientOverlay);
        let fg=[14303,1037,719];let bg=[182,65302,3911];
        let r=Ramp::linked(false);
        write(&mut p,r,fg,bg).unwrap();
        let mut copy=read(&p).unwrap();
        copy.resolve([65535;3],[0;3]);
        assert_eq!(copy.colors[0].value(),fg);assert_eq!(copy.colors[1].value(),bg);
        assert!(copy.colors.iter().all(|c|c.link.is_none()));
        let exact=copy.sampler().unwrap();
        assert_eq!(&exact.color(0.)[..3],&fg);assert_eq!(&exact.color(1.)[..3],&bg);
    }
}
