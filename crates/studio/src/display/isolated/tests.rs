use super::*;
use mousedraw_canvas::{Depth, Selection, mul, sample};

fn matte(fade:u8)->LayerMatte{LayerMatte{fade,touch:false}}

#[test]
fn display_targets_follow_active_multi_selection_groups_and_masks_without_siblings(){
    let mut doc=Document::new(259,133,Depth::Sixteen).unwrap();
    let mut group=Layer::empty(2,"group");
    group.group=true;
    group.opacity=37491;
    group.mask=Some(Tiles::default());
    group.mask_default=47915;
    let mut first=Layer::empty(3,"first");
    first.parent=Some(2);
    first.pixels.row_mut(0,0,259)[0]=[0,65535,0,65535];
    let mut sibling=Layer::empty(4,"sibling");
    sibling.parent=Some(2);
    sibling.pixels.row_mut(0,0,259)[0]=[65535,0,0,65535];
    let mut other=Layer::empty(5,"other");
    other.pixels.row_mut(0,1,259)[0]=[0,0,65535,65535];
    doc.layers.extend([group,first,sibling,other]);
    doc.active=3;
    doc.selection=Some(Selection::new(doc.dimensions(),9191));
    let before=sample(&doc,0,0,true);
    let ids=HashSet::from([5]);
    let mut t=Target::build(&doc,&ids);
    assert!(t.matches(&doc,&ids));
    t.bind(&doc);
    assert_eq!(t.doc.layers.iter().map(|l|l.id).collect::<Vec<_>>(),[2,3,5]);
    assert!(t.doc.selection.is_none() && t.doc.paper.is_none());
    assert!(t.doc.active_layer().pixels.same(&doc.active_layer().pixels));
    assert_eq!(sample(&t.doc,0,0,true),[0,65535,0,mul(37491,47915)]);
    assert_eq!(sample(&t.doc,0,1,true),[0,0,65535,65535]);
    t.release();
    assert_eq!(t.doc.stored_tiles(),0);
    assert_eq!(sample(&doc,0,0,true),before);
    assert_eq!(doc.selection.as_ref().unwrap().base(),9191);
    assert!(doc.layers.iter().all(|l|l.visible));
    doc.active=2;
    assert!(!t.matches(&doc,&ids));
    let mut whole=Target::build(&doc,&HashSet::new());
    whole.bind(&doc);
    assert_eq!(whole.doc.layers.iter().map(|l|l.id).collect::<Vec<_>>(),[2,3,4]);
    assert_eq!(sample(&whole.doc,0,0,true),[65535,0,0,mul(37491,47915)]);
}

#[test]
fn excluded_clipping_base_contributes_its_coverage_without_color_or_snapshot_copies(){
    let mut doc=Document::new(201,81,Depth::Sixteen).unwrap();
    let base=doc.active_mut();
    base.pixels.row_mut(0,0,201)[0]=[65535,0,0,32768];
    let mut mask=Tiles::default();
    mask.row_mut(0,0,201)[0]=[0,0,0,32768];
    base.mask=Some(mask);
    let vector=Selection::new(doc.dimensions(),32768);
    vector_mask::set(&mut doc,1,Some(&vector)).unwrap();
    let mut selected=Layer::empty(2,"overlay");
    selected.clip=true;
    selected.pixels.row_mut(0,0,201).fill([0,0,65535,65535]);
    doc.layers.push(selected);
    doc.active=2;
    let mut t=Target::build(&doc,&HashSet::new());
    t.bind(&doc);
    t.doc.check_tree().unwrap();
    assert!(t.doc.layer(1).is_none());
    assert_eq!(sample(&t.doc,0,0,true),[0,0,65535,mul(mul(32768,32768),32768)]);
    assert_eq!(sample(&t.doc,1,0,true),[0;4]);
    assert!(doc.active_layer().clip);
    assert_eq!(doc.layer(1).unwrap().pixels.row(0,0,201)[0],[65535,0,0,32768]);
    t.release();
    doc.layer_mut(1).unwrap().mask.as_mut().unwrap().row_mut(0,0,201)[0]=[0;4];
    t.bind(&doc);
    assert_eq!(sample(&t.doc,0,0,true),[0;4]);
    t.release();
    assert_eq!(t.doc.stored_tiles(),0);
}

#[test]
fn blank_spans_never_overlap_content_or_apply_fade_twice(){
    for bits in 0..512u32{
        let mut keys=vec![[0,0]];
        for x in 0..3 {
            for y in 0..3 {
                if bits&(1<<(x*3+y))!=0{keys.push([x+1,y+2]);}
            }
        }
        keys.push([4,6]);
        let mut seen=[0;9];
        gaps([1,2],[4,5],&keys,|[x0,y0],[x1,y1]|{
            assert!(x0<x1 && y0<y1 && x0>=1 && y0>=2 && x1<=4 && y1<=5);
            for x in x0..x1{
                for y in y0..y1{seen[((x-1)*3+y-2)as usize]+=1;}
            }
        });
        for (i,&count) in seen.iter().enumerate(){
            assert_eq!(count,if bits&(1<<i)==0{1}else{0});
        }
    }
    let mut runs=Vec::new();
    gaps([0,0],[512,512],&[],|a,b|runs.push((a,b)));
    assert_eq!(runs,[([0,0],[512,512])]);
}

#[test]
fn changing_fade_reuses_textures_but_dirty_neighbours_and_target_switches_refresh(){
    let mut doc=Document::new(640,128,Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0,0,640)[0]=[500,41000,29188,29540];
    let ids=HashSet::new();
    let ctx=Context::default();
    let mut proof=Proof::select(None,&doc,&ids,matte(68));
    proof.target.bind(&doc);
    let id=proof.surface.ensure(&ctx,&proof.target.doc,[0,0],1).id();
    proof.surface.ensure(&ctx,&proof.target.doc,[3,0],1);
    proof.target.release();
    let proof=Proof::select(Some(proof),&doc,&ids,matte(92));
    assert_eq!(proof.surface.board.as_ref().unwrap().matte.fade,92);
    assert_eq!(proof.surface.tiles[&([0,0],1)].image.id(),id);
    let mut primary=Projection{independent:Some(proof),..Default::default()};
    primary.invalidate(Change::Tiles([[1,0]].into()));
    let seen=&primary.independent.as_ref().unwrap().surface.tiles;
    assert!(seen[&([0,0],1)].dirty);
    assert!(!seen[&([3,0],1)].dirty);
    let new=Proof::select(primary.independent.take(),&doc,&HashSet::from([7]),matte(92));
    assert!(new.surface.tiles.is_empty());
    primary.independent=Some(new);
    primary.invalidate(Change::All);
    assert!(primary.independent.is_none());
}

#[test]
fn target_texture_uses_an_opaque_checker_before_the_single_vertex_fade(){
    let mut doc=Document::new(257,139,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(0,0,257)[0]=[65535,0,0,32768];
    let view=texture(&doc,[0,0],0,None,Some(matte(68)));
    assert_eq!(view[(2,1)],Color32::from_rgb(243,243,244));
    assert_eq!(view[(9,1)],Color32::from_rgb(235,235,238));
    assert_eq!(view[(129,1)],Color32::from_rgb(243,243,244));
    assert_eq!(view[(1,1)].a(),255);
    assert!(view[(1,1)].r().abs_diff(249)<=1);
    let touch=LayerMatte{touch:true,fade:100};
    let board=texture(&doc,[1,0],1,None,Some(touch));
    assert_eq!(board[(2,1)],Color32::from_rgb(239,239,241));
    assert_eq!(sample(&doc,0,0,true),[65535,0,0,32768]);
    for n in [0,1,8<<20,32<<20,192<<20,512<<20]{
        let (main,second)=budgets(n,true);
        assert_eq!(main+second,n);
        assert!(second<=64<<20);
        assert_eq!(budgets(n,false),(n,0));
    }
}
