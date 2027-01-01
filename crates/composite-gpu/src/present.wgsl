struct Projection {
    origin_x:vec4f,   // physical origin and physical document x-axis
    y_scale:vec4f,    // y-axis, physical scale, flags (sRGB, proof, matte, checks)
    shape:vec4u,      // document width, height, tile side and reduction
    paper:vec4f,
}

@group(0) @binding(2) var merged:texture_2d_array<u32>;
@group(0) @binding(3) var grid:texture_2d<u32>;
@group(0) @binding(4) var<uniform> projection:Projection;
@group(0) @binding(6) var proof_lut:texture_3d<f32>;
@group(0) @binding(7) var trilinear:sampler;

@vertex
fn show_vertex(@builtin(vertex_index) index:u32,@builtin(instance_index) n:u32,
               @location(0) span:u32)->@builtin(position) vec4f {
    if n==0u {return project(corner(index));}
    // Disjoint runs of 32x32 viewport cells. Adjacent vertices have
    // exactly the same binary coordinates, including at fractional zoom.
    let x=span & 255u;
    let right=(span>>8u) & 255u;
    let origin=vec2f(f32(x),f32(span>>16u));
    return project((origin+corner(index)*vec2f(f32(right-x),1.0))/32.0);
}

fn atlas_color(xy:vec2u,layer:u32)->vec4f {
    let color=vec4f(textureLoad(merged,vec2i(xy),i32(layer),0))/ONE;
    return vec4f(color.rgb*color.a,color.a);
}

fn tap(p:vec2u)->vec4f {
    let side=projection.shape.z;
    let index=textureLoad(grid,vec2i(p/vec2u(side)),0).r;
    if index==0u {return vec4f(0.0);}
    let slot=address(index-1u,side);
    return atlas_color(slot.xy+(p & vec2u(side-1u)),slot.z);
}

fn sample_projection(point:vec2f)->vec4f {
    let side=projection.shape.z;
    let block=projection.shape.w;
    let uv=point/f32(block)-vec2f(0.5);
    let p=vec2i(floor(uv));
    let t=fract(uv);
    let last=vec2i((projection.shape.xy-vec2u(1u))/vec2u(block));
    let lo=vec2u(clamp(p,vec2i(0),last));
    if all(t==vec2f(0.0)) {return tap(lo);}
    let hi=vec2u(clamp(p+vec2i(1),vec2i(0),last));
    // side = 128 >> level. If only the low coordinate bits differ,
    // all four clamped taps share one logical page, possibly a hole.
    if all((lo ^ hi)<vec2u(side)) {
        let index=textureLoad(grid,vec2i(lo/vec2u(side)),0).r;
        if index==0u {return vec4f(0.0);}
        let slot=address(index-1u,side);
        let first=slot.xy+(lo & vec2u(side-1u));
        let next=first+(hi-lo);
        let a=atlas_color(first,slot.z);
        let b=atlas_color(vec2u(next.x,first.y),slot.z);
        let c=atlas_color(vec2u(first.x,next.y),slot.z);
        let d=atlas_color(next,slot.z);
        return mix(mix(a,b,t.x),mix(c,d,t.x),t.y);
    }
    // Across a seam even a missing first page can have visible neighbours.
    let a=tap(lo);
    let b=tap(vec2u(hi.x,lo.y));
    let c=tap(vec2u(lo.x,hi.y));
    let d=tap(hi);
    return mix(mix(a,b,t.x),mix(c,d,t.x),t.y);
}

fn to_linear(c:vec3f)->vec3f {
    return select(pow((c+vec3f(0.055))/1.055,vec3f(2.4)),c/12.92,c<=vec3f(0.04045));
}

@fragment
fn show_fragment(@builtin(position) position:vec4f)->@location(0) vec4f {
    let d=position.xy-projection.origin_x.xy;
    let x=projection.origin_x.zw;
    let y=projection.y_scale.xy;
    let p=vec2f(d.x*y.y-d.y*y.x,d.y*x.x-d.x*x.y)/(x.x*y.y-y.x*x.y);
    let border=min(p,vec2f(projection.shape.xy)-p);
    let clip=clamp(min(border.x,border.y)*projection.y_scale.z+0.5,0.0,1.0);
    if clip<=0.0 {return vec4f(0.0);}
    var value=sample_projection(p);
    let flags=u32(projection.y_scale.w);
    let matte=(flags&4u)!=0u;
    if value.a<=0.0 && !matte {return vec4f(0.0);}
    // Opaque paper is resolved in the document's gamma space. Translucent
    // paper has already been drawn by the caller and remains a backdrop.
    if !matte && projection.paper.a>=1.0 {
        value=vec4f(value.rgb+projection.paper.rgb*(1.0-value.a),1.0);
    }
    if (flags&2u)!=0u && value.a>0.0 {
        let uvw=(clamp(value.rgb/value.a,vec3f(0.0),vec3f(1.0))*32.0+vec3f(0.5))/33.0;
        let rgb=textureSampleLevel(proof_lut,trilinear,uvw,0.0).rgb;
        value=vec4f(rgb*value.a,value.a);
    }
    // Resolve the display-only background after proofing the target.
    // Apply opacity once, including at a transparent or absent tile.
    if matte {
        var bg=projection.paper.rgb;
        if (flags&8u)!=0u {
            let cell=vec2u(max(p,vec2f(0.0)));
            let dark=((cell.x ^ cell.y)&8u)!=0u;
            bg=select(vec3f(243.0,243.0,244.0),vec3f(235.0,235.0,238.0),dark)/255.0;
        }
        value=vec4f(value.rgb+bg*(1.0-value.a),1.0)*projection.paper.a;
    }
    value*=clip;
    if (flags&1u)!=0u {
        return vec4f(to_linear(value.rgb),value.a);
    }
    return value;
}
