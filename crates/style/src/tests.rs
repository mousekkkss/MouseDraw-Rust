use super::*;
struct Patch{rect:Rect,color:Color}
impl Pixels for Patch{
    fn size(&self)->[u32;2]{[4096,96]}
    fn bounds(&self)->Rect{self.rect}
    fn read(&self,x:u32,y:u32,out:&mut[Color]){
        assert!(x+out.len()as u32<=4096&&y<96);
        for (j,c)in out.iter_mut().enumerate(){
            *c=if self.rect.contains(x+j as u32,y){self.color}else{CLEAR};
        }
    }
}
fn patch()->Patch{Patch{rect:Rect::new(120,22,8,20),color:[3129,33001,51481,65535]}}
fn program(p:Step)->Program{Program::new(Style{items:vec![p],..Style::default()}).unwrap()}
fn point(e:&Program,s:&Patch,x:u32,y:u32,a:Appearance)->Sample{
    let b=e.prepare(s,Rect::new(x,y,1,1)).unwrap();e.composite(&b,x,y,a)
}
#[test]
fn parse_resolves_old_mask_defaults_and_stabilizes_effect_ids(){
    let s=Style::read(serde_json::json!({"items":[{"kind":"dropShadow","id":"blend"},{"kind":"tone","id":"blend"}],"extension":8})).unwrap();
    assert_eq!(s.items[0].distance,9.);
    assert_ne!(s.items[0].id,s.items[1].id);assert_ne!(s.items[0].id,"blend");
    assert!(s.interior_as_group&&s.mask_hides_effects&&s.vector_hides_effects);
    assert!(!s.backdrop_effects);
    assert_eq!(s.extra["extension"],8);
    assert_eq!(s,Style::parse(&serde_json::to_vec(&s).unwrap()).unwrap());
    assert!(Style::read(serde_json::json!({"items":[{"kind":"stroke","size":513}]})).is_err());
    assert!(Style::read(serde_json::json!({"items":[{"kind":"texture"}]})).is_err());
}
#[test]
fn invalid_inputs_do_not_allocate_unbounded_fields(){
    let mut p=Step::new(Kind::Bevel);p.depth=f64::NAN;
    assert!(p.validate().is_err());
    let e=program(Step::new(Kind::LineExtract));
    assert!(e.prepare(&patch(),Rect::new(0,0,129,128)).is_err());
    assert!(e.prepare(&patch(),Rect::new(0,0,0,0)).is_err());
    assert!(e.prepare(&patch(),Rect::new(u32::MAX,0,1,1)).is_err());
    assert!(Swatch::new(u32::MAX,u32::MAX,&[]).is_err());
    let mut s=Style::default();
    for _ in 0..MAX_EFFECTS{s.add(Kind::Stroke).unwrap();}
    assert!(s.add(Kind::Stroke).is_err());
}
#[test]
fn exact_words_reject_stale_companion_data(){
    let color=[301,20002,55013,33331];
    let sw=Swatch::new(1,1,&[color]).unwrap();
    assert_eq!(sw.pixels().unwrap(),vec![color]);
    let mut bg=Swatch::new(1,1,&[CLEAR]).unwrap();bg.rgba16=sw.rgba16.clone();
    assert_eq!(bg.pixels().unwrap(),vec![CLEAR]);
    let mut p=Step::new(Kind::PatternOverlay);p.pattern=Pattern::Custom;p.swatch=Some(Arc::new(sw.clone()));
    assert_eq!(pattern_tile(&p).unwrap(),sw);
    p.swatch=None;p.pattern=Pattern::Check;p.size=6.;
    let cell=pattern_tile(&p).unwrap();assert_eq!((cell.width,cell.height),(12,12));
    let v=cell.pixels().unwrap();assert_ne!(v[0],v[6]);assert_eq!(v[0],v[6*12+6]);
    p.set_color(false,[1,2,3]);assert_eq!(p.color_words(false),[1,2,3]);
    p.color="#ff0000".into();assert_eq!(p.color_words(false),[65535,0,0]);
}
#[test]
fn antialiased_body_alpha_is_applied_once_and_low_bits_survive(){
    let mut s=patch();s.color[3]=23017;
    let mut style=Style::default();style.add(Kind::ColorOverlay).unwrap();style.add(Kind::ColorOverlay).unwrap();
    style.items[0].set_color(false,[117,2095,44839]);
    let e=Program::new(style).unwrap();
    let a=point(&e,&s,124,23,Appearance::default());
    assert_eq!(a.pixel,[117,2095,44839,23017]);
    let b=point(&e,&s,124,23,Appearance{fill:0,opacity:32819,..Appearance::default()});
    assert_eq!(b.alpha,mul(23017,32819));
    let mut p=Step::new(Kind::GradientOverlay);
    p.set_color(false,[17,28,31]);p.set_color(true,[17,28,31]);
    assert_eq!(point(&program(p),&s,124,23,Appearance::default()).pixel,[17,28,31,23017]);
}
#[test]
fn exterior_stroke_crosses_a_tile_but_never_whitens_translucent_paint(){
    let mut s=patch();s.color[3]=19321;
    let e=program(Step::new(Kind::Stroke));
    assert_eq!(point(&e,&s,124,32,Appearance::default()).pixel,s.color);
    assert_eq!(point(&e,&s,128,32,Appearance::default()).pixel,[65535;4]);
    assert_eq!(point(&e,&s,132,32,Appearance::default()).pixel,CLEAR);
}
#[test]
fn large_shift_moves_the_read_window_and_keeps_the_halo_small(){
    let mut p=Step::new(Kind::DropShadow);p.size=0.;p.opacity=1.;p.angle=180.;p.global=false;p.distance=2048.;
    let e=program(p);
    assert!(e.padding()>=2048);
    assert_eq!(point(&e,&patch(),2174,30,Appearance::default()).alpha,65535);
    assert_eq!(point(&e,&patch(),2176,30,Appearance::default()).alpha,0);
}
#[test]
fn range_gate_distinguishes_adjacent_words_and_sees_pre_knockout_rgb(){
    let mut style=Style::default();style.knockout=Knockout::Deep;
    style.blend_if.get_mut(&Band::Red).unwrap().source=[0,255,255,255];
    style.blend_if.get_mut(&Band::Blue).unwrap().under=[128,128,255,255];
    let e=Program::new(style).unwrap();
    let mut s=patch();let mut ap=Appearance{back:[80,90,51000,65535],..Appearance::default()};
    assert_eq!(point(&e,&s,124,32,ap).alpha,s.color[0]);
    s.color[0]+=1;assert_eq!(point(&e,&s,124,32,ap).alpha,s.color[0]);
    ap.fill=0;let cut=point(&e,&s,124,32,ap);
    assert_eq!(cut.deep,s.color[0]);assert_eq!(cut.pixel[3],65535-s.color[0]);
    ap.back[2]=100;assert_eq!(point(&e,&s,124,32,ap).pixel,ap.back);
}
#[test]
fn knockout_reveals_group_entry_and_preserves_disabled_channels(){
    let e=Program::new(Style{knockout:Knockout::Shallow,channels:[true,false,true],..Style::default()}).unwrap();
    let ap=Appearance{back:[100,200,300,65535],under:[777,888,999,65535],fill:0,..Appearance::default()};
    let cut=point(&e,&patch(),124,32,ap);
    assert_eq!(cut.pixel,[777,200,999,65535]);assert_eq!(cut.deep,0);
}
#[test]
fn fifteen_pass_families_agree_for_stripes_and_point_queries(){
    let s=patch();
    let ap=Appearance{back:[37212,28733,20109,28439],coverage:55551,..Appearance::default()};
    for &kind in Kind::ALL{
        let p=Step::new(kind);
        let e=program(p);
        let b=e.prepare(&s,Rect::new(114,16,25,40)).unwrap();
        for (x,y)in [(115,19),(121,24),(127,27),(128,24),(134,43)]{
            let a=point(&e,&s,x,y,ap);
            assert_eq!(a,e.composite(&b,x,y,ap),"{kind:?} ({x},{y})");
        }
    }
}
#[test]
fn curve_nodes_interpolate_and_four_handles_do_not_divide_by_zero(){
    let nodes=[Knot{x:0.,y:0.,curved:true},Knot{x:0.4,y:0.9,curved:true},Knot{x:1.,y:0.3,curved:false}];
    assert!((evaluate(Contour::Linear,Some(&nodes),0.4)-0.9).abs()<1e-12);
    assert_eq!(split_weight(0.,OPEN),1.);assert_eq!(split_weight(255.,OPEN),1.);
    assert_eq!(split_weight(15.,[10,20,30,40]),0.5);
}
