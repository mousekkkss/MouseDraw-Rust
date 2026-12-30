//! Synthetic geometry and colours only. No capture or file IO.
use super::*;
use crate::drafting::geometry::Knot;
use egui::emath::Rot2;

impl Desk{
    pub(crate) fn creative_selection_example(&mut self,n:u8){
        self.creative_example(0);
        self.creative_selection_close(false);
        self.creative_selection_tool(match n{0=>6,1=>0,2=>2,_=>5});
        let Some(s)=self.selections.creative.as_mut()else{panic!("selection inactive: {}",self.message);};
        let [w,h]=s.size.map(|x|x as f32);
        let unit=w.min(h);
        let at=|x:f32,y:f32|pos2(x*w,y*h);
        let context=mousedraw_workset::Context::standalone();
        let work=Work::new(&context,64*MIB);
        let outer=[(-0.34,-0.21),(0.34,-0.21),(0.34,0.21),(-0.34,0.21)]
            .map(|(x,y)|at(0.49,0.42)+Rot2::from_angle(-0.18)*vec2(x*w,y*h));
        let shape=mask::Shape::Polygon(outer.iter().map(|p|[p.x,p.y]).collect());
        let rect=mask::rasterize(s.size,&shape,true,work).unwrap();
        let oval=contour::Oval{center:at(0.52,0.43),radii:vec2(0.22,0.126)*unit,angle:0.53};
        let hole=mask::rasterize(s.size,&oval.shape(),true,work).unwrap();
        let selected=mask::combine(Some(&rect),&hole,Mode::Subtract,work).unwrap();
        s.current=Some(selected);
        match n{
            0=>{
                self.selections.options.mode=Mode::Subtract;
                s.sketch.mode=Mode::Subtract;s.sketch.base=Some(rect);s.sketch.oval=Some(oval);
            }
            1=>s.popup=Popup::Tools,
            2=>{
                s.popup=Popup::Options;
                self.selections.options.all_layers=true;
                self.selections.options.tolerance=43.;
            }
            _=>{
                let p=&mut s.sketch.path;
                p.nodes=[at(0.21,0.25),at(0.36,0.48),at(0.66,0.59),at(0.76,0.32),at(0.58,0.17)]
                    .map(Knot::new).to_vec();
                p.nodes[1].smooth=true;
                p.nodes[1].handle=Some(vec2(0.126,0.046)*unit);
                p.nodes[2].rise=0.11*unit;
            }
        }
        self.selections.overlay.invalidate();
    }
    pub(crate) fn creative_selection_ready(&self)->bool{
        self.creative_selecting()&&!self.selections.busy()&&self.selections.overlay.ready()
    }
}
