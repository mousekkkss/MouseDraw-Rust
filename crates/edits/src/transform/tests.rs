use super::*;

fn fixture()->Document{
    let mut d=Document::new(279,139,Depth::Sixteen).unwrap();
    for x in 125..130{
        d.active_mut().pixels.row_mut(x,75,279)[0]=[x as u16,333,13,22371];
    }
    let mut s=Selection::new([279,139],FULL);s.row_mut(128,75)[0]=28936;
    s.install_mask(d.active_mut());
    d
}
#[test]
fn affine_rotation_and_projective_inverse_agree_at_subpixel_precision(){
    let origin=[37.55,242.5];
    let matrix=Matrix::scale([1.6,-0.84]).then(Matrix::rotation(1.11)).about(origin).then(Matrix::translation([2.,8.]));
    let [x,y]=matrix.map(origin);
    assert!((x-origin[0]-2.).abs()<1e-10&&(y-origin[1]-8.).abs()<1e-10);
    let frame=rectangle([12.,7.,230.,81.]);
    let to=[[0.,0.],[91.,22.],[92.,142.],[-227.,125.]];
    let p=Matrix::projection(frame,to).unwrap();
    let inv=p.inverse().unwrap();
    for (a,b) in frame.into_iter().zip(to){
        assert!(sub(p.map(a),b).iter().all(|v|v.abs()<1e-8));
        assert!(sub(inv.map(b),a).iter().all(|v|v.abs()<1e-8));
    }
    let invalid=[to[0],to[3],to[1],to[2]];
    assert!(Matrix::projection(frame,invalid).is_err());
    assert!(Matrix::projection(frame,[[0.,0.];4]).is_err());
}
#[test]
fn mirror_moves_mask_and_preserves_paint_bits_across_tile_boundary(){
    let c=Context::standalone();let mut w=Work::new(&c,16<<20);
    let mut d=fixture();
    let opt=Options::default();
    let bounds=range(&d,&[],opt,&w).unwrap();
    assert_eq!(bounds,[125.,75.,130.,76.]);
    let f=Field::mapped(bounds,Matrix::scale([-1.,1.]).about(center(bounds))).unwrap();
    apply(&mut d,&[],&f,opt,&mut w).unwrap();
    let l=d.active_layer();
    for x in 125..130{assert_eq!(l.pixels.pixel(x,75),[(254-x) as u16,333,13,22371]);}
    assert_eq!(l.mask.as_ref().unwrap().pixel(126,75),alpha(28936));
    assert_eq!(l.mask.as_ref().unwrap().pixel(125,75),alpha(FULL));
    d.active_mut().mask_linked=false;
    let before=d.active_layer().mask.clone().unwrap();
    apply(&mut d,&[],&f,opt,&mut w).unwrap();
    assert!(before.same(d.active_layer().mask.as_ref().unwrap()));
}
#[test]
fn copy_preserves_original_and_local_cut_moves_just_the_selected_pixels(){
    let c=Context::standalone();let mut w=Work::new(&c,32<<20);
    let mut d=fixture();
    let opt=Options{copy:true,..Default::default()};
    let area=range(&d,&[],opt,&w).unwrap();
    let f=Field::mapped(area,Matrix::translation([25.,13.])).unwrap();
    let prior=d.active_layer().pixels.clone();
    apply(&mut d,&[],&f,opt,&mut w).unwrap();
    assert_eq!(d.layers.len(),2);assert!(prior.same(&d.layers[0].pixels));
    assert_eq!(d.active_layer().pixels.pixel(153,88),prior.pixel(128,75));
    d.selection=Some(Selection::rectangle(d.dimensions(),[152,88],[154,89]));
    let opt=Options::default();
    let f=Field::mapped(range(&d,&[],opt,&w).unwrap(),Matrix::translation([-70.,-70.])).unwrap();
    apply(&mut d,&[],&f,opt,&mut w).unwrap();
    let result=&d.active_layer().pixels;
    assert_eq!(result.pixel(153,88),CLEAR);
    assert_eq!(result.pixel(83,18),prior.pixel(128,75));
    assert_eq!(result.pixel(151,88),prior.pixel(126,75));
    assert_eq!(d.selection.unwrap().bounds(),Some([82,18,84,19]));
}
#[test]
fn mesh_and_pins_interpolate_through_rotation_and_subpixel_translation(){
    let frame=[4.,16.,334.,411.];
    let pins=[Pin{origin:[14.,10.],target:[24.,20.]},Pin{origin:[14.,110.],target:[-76.,20.]}];
    let warped=deform([34.,100.],&pins,0.75);
    assert!(sub(warped,[-66.,40.]).iter().all(|v|v.abs()<1e-7));
    let mesh=Mesh::puppetry(frame,&pins,8,0.75).unwrap();
    let field=Field::mesh(&mesh).unwrap();
    let old=field.source_at(warped).unwrap();
    assert!(sub(old,[34.,100.]).iter().all(|v|v.abs()<1e-7));
    assert!(sub(field.map_point(old),warped).iter().all(|v|v.abs()<1e-7));
    let mut mesh=Mesh::uniform(frame,3,4).unwrap();
    mesh.destination[6]=[230.75,111.25];
    let field=Field::mesh(&mesh).unwrap();
    let q=field.source_at(mesh.destination[6]).unwrap();
    assert!(sub(q,mesh.source[6]).iter().all(|v|v.abs()<1e-7));
}
#[test]
fn resample_of_grid_identity_preserves_hidden_color_and_sparse_auxiliary_plane(){
    let c=Context::standalone();let mut w=Work::new(&c,32<<20);
    let mut d=fixture();
    let at=[100,3,249,0];d.active_mut().pixels.row_mut(21,23,279)[0]=at;
    d.planes.insert("test".into(),d.active_layer().pixels.clone());
    let mesh=Mesh::uniform(canvas(d.dimensions()),7,5).unwrap();
    let f=Field::mesh(&mesh).unwrap();
    remap_document(&mut d,&f,[279,139],Kernel::Lanczos,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(21,23),at);
    assert_eq!(d.planes["test"].pixel(21,23),at);
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(128,75)[3],28936);
}
#[test]
fn budget_and_locks_abort_the_entire_layer_set(){
    let c=Context::standalone();let mut w=Work::new(&c,32<<20);
    let mut d=fixture();
    let before=d.active_layer().pixels.clone();d.active_mut().link=Some(1);
    let mut other=Layer::empty(2,"同组");other.link=Some(1);other.lock_position=true;d.layers.push(other);
    let opt=Options::default();
    let f=Field::mapped(canvas(d.dimensions()),Matrix::translation([4.,-13.])).unwrap();
    assert!(apply(&mut d,&[],&f,opt,&mut w).is_err());
    d.layers[1].lock_position=false;
    assert!(apply(&mut d,&[],&f,opt,&mut Work::new(&c,1024)).is_err());
    assert!(before.same(&d.active_layer().pixels));
}
