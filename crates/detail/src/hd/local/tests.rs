use super::*;

#[test]
fn both_shader_storage_modes_validate(){
    for precision in [Precision::Fast,Precision::Exact]{
        let source=shader(precision);
        let module=naga::front::wgsl::parse_str(&source).unwrap_or_else(|e|panic!("{}",e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(),naga::valid::Capabilities::empty())
            .validate(&module).unwrap();
        let bytes=if precision==Precision::Fast{
            bytemuck::bytes_of(&[0u16,0,0,0x3c00]).to_vec()
        }else{
            bytemuck::bytes_of(&[0f32,0.,0.,1.]).to_vec()
        };
        let ctx=Context::standalone();
        assert_eq!(read_image(&bytes,1,precision,&ctx).unwrap()[0],[0.,0.,0.,1.]);
        assert!(read_image(&bytes[..4],1,precision,&ctx).is_err());
    }
    let values=[f32::INFINITY,0.,0.,1.];
    assert!(read_image(bytemuck::bytes_of(&values),1,Precision::Exact,&Context::standalone()).is_err());
}
fn synthetic(mut values:Vec<Rgba>,populate:bool)->model::Weights{
    let mut layers=Vec::new();
    let mut pos=0;
    for (name,ic,oc) in model::spec(){
        let input=ic.div_ceil(4);
        let output=oc.div_ceil(4);
        let bias=pos+input*4*9*output;
        layers.push(model::Conv{inputs:input as u32,outputs:output as u32,kernel:pos as u32,bias:bias as u32});
        if populate{
            values.resize(bias+output,[0.;4]);
            // An analytic positive signal passes through the last three
            // channels appended by the previous dense layer, or raw RGB.
            let tail=if ic>64{ic-32}else{0};
            for c in 0..3{
                values[pos+(input*16+tail+c)*output][c]=if name=="conv_body"{0.0625}else{1.};
            }
        }
        pos=bias+output;
    }
    model::Weights{layers,values,gain:0.2}
}
#[test]
fn the_96_dispatches_have_disjoint_destinations_and_bounded_residuals(){
    let weights=synthetic(Vec::new(),false);
    for [w,h] in [[1,1],[15,13],[112,141],[160,160]]{
        let schedule=Schedule::new([w,h],&weights.layers,0.2);
        assert_eq!(schedule.uniforms.len(),96);
        let n=w*h;
        assert_eq!(schedule.uniforms[0][2],BASE*n);
        assert_eq!(schedule.uniforms[95][3],RESULT*n);
        for p in &schedule.uniforms{
            let src=p[2]..p[2]+p[4]*(p[0]>>p[9])*(p[1]>>p[9]);
            let dst=p[3]..p[3]+p[5]*p[0]*p[1];
            assert!(src.end<=dst.start||dst.end<=src.start);
            assert!(dst.end<=SLOTS*n&&src.end<=SLOTS*n);
            if p[8]<=4&&p[0]==w{
                for skip in [64*n,80*n]{
                    assert!(dst.end<=skip||dst.start>=skip+16*n);
                    assert!(src.end<=skip||src.start>=skip+16*n);
                }
            }
        }
    }
}

#[test]
#[ignore="requires Vulkan or DX12, a software adapter is acceptable for the tiny synthetic fixture"]
fn synthetic_gpu_dense_skip_and_resize_match_the_analytic_solution(){
    let ctx=Context::standalone();
    let weights=synthetic(Vec::new(),true);
    let session=Local::device(weights,true,&ctx).unwrap();
    let pixels=(0..15).map(|i|[i as f32/32.,0.33,0.0625,0.]).collect::<Vec<_>>();
    let gain=1.+0.0625*(1.+0.2*1.2f32.powi(3)).powi(6);
    for precision in [Precision::Exact,Precision::Fast]{
        let runner=session.runner(15,precision).unwrap();
        let result=runner.infer(&pixels,[5,3],&ctx,|_|{}).unwrap();
        let tolerance=if precision==Precision::Exact{0.000002}else{0.0015};
        for y in 0..12{
            for x in 0..20{
                let p=result[y*20+x];
                let q=pixels[y/4*5+x/4];
                for k in 0..3{
                    let predicted=q[k]*gain;
                    assert!((p[k]-predicted).abs()<tolerance,
                        "{precision:?} x={x} y={y} c={k} got {} expected {predicted}",p[k]);
                }
                assert_eq!(p[3],1.);
            }
        }
    }
    drop(session);
    check_late_tile_failure(&ctx);
}

fn check_late_tile_failure(ctx:&Context){
    const CAP:usize=128<<20;
    let mut weights=synthetic(Vec::new(),true);
    let last=weights.layers.last().unwrap();
    let centre=last.kernel+16*last.inputs*last.outputs;
    weights.values[centre as usize][0]=64.;
    let session=Local::device(weights,true,ctx).unwrap();
    // Enough width to commit one visibly altered tile before the bright
    // red end of the second tile makes both prediction modes invalid.
    let mut pixels=Tiles::default();
    let mut row=[[317,26418,48935,24033];166];
    row[149..].fill([65535,998,435,45579]);
    pixels.blit([0,0],[166,1],&row,166);
    let source=Plane{area:[0,0,166,1],pixels};
    let original=source.pixels.token();
    let options=Settings{model:Model::Anime,size:Size::X2,aa:0,precision:Precision::Fast,
        color_fix:false,..Default::default()};
    let expected=render(&source,&options,false,Depth::Sixteen,CAP,ctx).unwrap();
    let mut progress=Vec::new();
    let got=render_with(&source,&options,false,Depth::Sixteen,CAP,ctx,Some(&session),
        |p|progress.push(p)).unwrap();
    assert_eq!(got.engine,Engine::Edge);
    assert_eq!(got.precision,Precision::Exact);
    assert!(got.fallback.as_deref().is_some_and(|s|s.contains(BAD_VALUES)),"{:?}",got.fallback);
    assert!(progress.iter().any(|p|(p-0.525).abs()<1e-5),"first tile must finish");
    assert!(progress.iter().all(|p|(0.0..=1.0).contains(p)));
    assert!(progress.windows(2).all(|v|v[0]<=v[1]));
    assert_eq!(progress.last(),Some(&1.));
    assert!(original.matches(&source.pixels));
    assert_eq!(got.plan,expected.plan);
    assert_eq!(got.image.area,[0,0,332,2]);
    for y in 0..2{
        for x in 0..332{
            assert_eq!(got.image.pixels.pixel(x,y),expected.image.pixels.pixel(x,y),"{x},{y}");
        }
    }
}
