// A is the worker's active-layer snapshot. B excludes both A and paper.
// D is a temporary signed difference from A after earlier drag impressions.
@group(2) @binding(0) var active_plane: texture_2d<u32>;
@group(2) @binding(1) var below_plane: texture_2d<u32>;
@group(2) @binding(2) var stroke_start: texture_2d<u32>;
@group(2) @binding(3) var previous_delta: texture_2d<f32>;
@group(2) @binding(4) var soft_contacts: texture_2d<f32>;

fn contour(s:Impression) -> f32 {
    let p=sample_point(s);
    let delta=p-s.a.xy;
    let r=vec2f(s.a.z,s.c.z);
    let len=s.drag.z;
    var dist=length(delta);
    var t=0.0;
    if len<=abs(r.y-r.x)+0.00001 {
        if r.y>r.x {
            t=1.0;
            dist=length(p-s.c.xy);
        }
    } else {
        let across=abs(dot(delta,vec2f(-s.drag.y,s.drag.x)));
        let along=clamp(dot(delta,s.drag.xy)+across*s.drag.w,0.0,len);
        t=along/len;
        dist=length(delta-along*s.drag.xy);
    }
    let radius=mix(r.x,r.y,t);
    let width=0.5*params.style.x;
    let effective=max(radius,width);
    let thin=min(radius/width,1.0);
    let gain=select(thin,thin*thin,len<0.00001);
    let inner=max(0.0,s.b.z*effective-width);
    let outer=effective+width;
    return gain*mix(s.ink.x,s.ink.y,t)*clamp((outer-dist)/(outer-inner),0.0,1.0);
}

fn crop_address(q:vec2i) -> vec2i {
    return clamp(q,vec2i(0),vec2i(params.crop.zw)-vec2i(1));
}

fn substrate(t:texture_2d<u32>,q:vec2i) -> vec4f {
    let v=vec4f(textureLoad(t,q,0))/65535.0;
    return vec4f(v.rgb*v.a,v.a);
}

fn lower_at(q:vec2i) -> vec4f {
    if (params.effect.y & 4u)==0u {return vec4f(0.0);}
    return substrate(below_plane,q);
}

fn moving(q:vec2i) -> vec4f {
    return substrate(active_plane,q)+textureLoad(previous_delta,q,0);
}

fn load_pick(q:vec2i) -> vec4f {
    let j=crop_address(q);
    var a=moving(j);
    if (params.effect.y & 2u)!=0u {
        a+=lower_at(j)*(1.0-a.a);
    }
    return a;
}

fn pick(q:vec2f,drag:vec4f) -> vec4f {
    let offset=q+drag.xy/f32(params.effect.z);
    let f=fract(offset);
    let j=vec2i(floor(offset));
    let top=mix(load_pick(j),load_pick(j+vec2i(1,0)),f.x);
    let bottom=mix(load_pick(j+vec2i(0,1)),load_pick(j+vec2i(1,1)),f.x);
    var value=mix(top,bottom,f.y);
    if drag.w>0.0 {
        let center=vec2i(floor(offset+vec2f(0.5)));
        let span=max(1,i32(round(drag.z/f32(params.effect.z))));
        let x=vec2i(span,0);
        let y=vec2i(0,span);
        let neighbors=load_pick(center+x)+load_pick(center-x)+load_pick(center+y)+load_pick(center-y);
        value=value*(1.0-4.0*drag.w)+neighbors*drag.w;
    }
    return value;
}

// Round into a word after each contact. Only the combined mask moves the
// underlying pigment, so dense marks do not perform repeated resampling.
fn soft_mask(s:Impression) -> f32 {
    let first=i32(s.options.y);
    let end=first+i32(s.options.z);
    let p=sample_point(s);
    var mask=0.0;
    for(var i=first; i<end; i+=1) {
        let head=textureLoad(soft_contacts,vec2i(i,0),0);
        let local=(p-head.xy)/head.z;
        let d2=dot(local,local);
        if d2>=1.0 {continue;}
        if d2<=head.w*head.w {return s.ink.a;}
        let t=(sqrt(d2)-head.w)/(1.0-head.w);
        let w=select((1.0-t)*(131.0/(255.0*0.52)),1.0-t*(124.0/(255.0*0.48)),t<0.48);
        mask=floor(mask+(65535.0-mask)*w+0.5);
        if mask>=65535.0 {break;}
    }
    return s.ink.a*(mask/65535.0);
}

// One ordered drag pass per retained pickup. Read only the previous
// deposit, then copy the changed rectangle for the following pickup.
@fragment
fn fs_drag(s:Impression) -> @location(0) vec4f {
    var amount=0.0;
    if s.options.x==7.0 {
        amount=soft_mask(s);
    } else {
        amount=paint_amount(s).a;
    }
    if amount<=0.0 {discard;}
    let q=vec2i(s.position.xy);
    let first=substrate(active_plane,q);
    let before=first+textureLoad(previous_delta,q,0);
    let picked=pick(vec2f(q),s.drag);
    if (params.effect.y & 1u)!=0u {
        if before.a<=0.0 || picked.a<=0.0 {discard;}
        let rgb=before.rgb*(1.0-amount*picked.a)+picked.rgb*(amount*before.a);
        return vec4f(rgb-first.rgb,0.0);
    }
    return mix(before,picked,amount)-first;
}

// Smallest legal premultiplied overlay that takes the visible substrate
// from the last confirmed colour to the new one. Identical pixels emit
// zero, including empty space inside a large rotated update rectangle.
fn correction(before:vec3f,after:vec3f) -> vec4f {
    let change=after-before;
    let epsilon=vec3f(1.0e-7);
    let up=change/max(vec3f(1.0)-before,epsilon);
    let down=-change/max(before,epsilon);
    let required=max(up,down);
    let weight=clamp(max(required.x,max(required.y,required.z)),0.0,1.0);
    let source=clamp(change+before*weight,vec3f(0.0),vec3f(weight));
    return vec4f(source,weight);
}

fn word_color(color:vec4f)->vec4u {
    return encode(vec4f(color.rgb / max(color.a, 1.0e-7), color.a));
}

fn mounted_ink(base:vec4f,deposit:vec4f,mode:u32,doc:vec2f)->vec4f {
    let locked=(params.effect.y & 1u)!=0u;
    if deposit.a<=0.0 || (locked && (base.a<=0.0 || mode>=27u)) { return base; }
    if mode==28u {return base*(1.0-deposit.a);}
    if mode==27u {return base+deposit*(1.0-base.a);}
    var prior=word_color(base);
    if locked {prior.a=WORD;}
    let source=word_color(deposit);
    let reduction=params.effect.y>>16u;
    if reduction>0u && prior.a>0u && source.a>0u && mode>1u && mode<27u {
        let dst=vec4f(prior)/ONE;
        let top=vec4f(source)/ONE;
        let kept=dst.a*(1.0-top.a);
        let total=kept+top.a;
        let fraction=dst.a*(1.0-f32(reduction)/ONE);
        let mixed=mix(top.rgb,intersection(mode,vec3f(prior.rgb),vec3f(source.rgb)),fraction);
        let alpha=select(total,base.a,locked);
        return vec4f((dst.rgb*kept+mixed*top.a)*(alpha/total),alpha);
    }
    let output=composite(prior,source,WORD,mode,vec2u(max(doc,vec2f(0.0))));
    let alpha=select(f32(output.a)/ONE,base.a,locked);
    return vec4f(vec3f(output.rgb)*(alpha/ONE),alpha);
}

// Resolve the active layer and its backdrop at the same texel *before*
// doing any downsampling. The underlying colour can vary across the
// filtered pen edge, so filtering the two masks independently is unsafe.
struct Contact {
    before: vec3f,
    delta: vec3f,
}

fn visible(a:vec4f,background:vec3f)->vec3f {
    return a.rgb*params.base.a+background*(1.0-a.a*params.base.a);
}

fn contact_at(point:vec2i)->Contact {
    let stride=i32(params.effect.z);
    let q=(point-vec2i(params.crop.xy))/stride;
    let doc=vec2f(point)+vec2f(0.5);
    let paint=substrate(active_plane,q);
    let lower=lower_at(q);
    let back=lower.rgb+params.base.rgb*(1.0-lower.a);
    let unchanged=Contact(visible(paint,back),vec3f(0.0));
    var drag=vec4f(0.0);
    if params.effect.x==2u {drag=textureLoad(fresh_map,q,0);}
    var a=paint;
    var difference=drag;
    if params.effect.x!=2u {
        let fresh=textureLoad(fresh_map,q,0);
        if fresh.a<=0.0 {return unchanged;}
        let cap=params.style.y;
        if (params.effect.y & 8u)!=0u {
            // A constant-colour continuous stroke moves premultiplied RGBA
            // along one segment. Select its farthest point independently of
            // when the overlapping coverage was first committed.
            var original=paint;
            if (params.effect.y & 16u)!=0u {
                original=vec4f(0.0);
            } else if (params.effect.y & 32u)==0u {
                original=substrate(stroke_start,q);
            }
            let locked=(params.effect.y & 1u)!=0u;
            let brush=((params.effect.y>>8u)&255u)==1u;
            let end_alpha=select(1.0,original.a,locked);
            let end=select(vec4f(0.0),vec4f(fresh.rgb/fresh.a,1.0)*end_alpha,brush);
            let candidate=mix(original,end,cap*fresh.a);
            let next=select(min(paint,candidate),max(paint,candidate),end>=original);
            return Contact(unchanged.before,visible(next,back)-unchanged.before);
        }
        let change=accumulate_ink(q,fresh,cap);
        let old=change.previous;
        var goal=change.goal;
        if params.effect.x==4u {goal=max(old,fresh*cap);}
        let weight=clamp((goal.a-old.a)/max(1.0-old.a,1.0e-7),0.0,1.0);
        let ink=(params.effect.y>>8u)&255u;
        if ink>1u {
            a=mounted_ink(paint,old,ink-1u,doc);
            difference=mounted_ink(paint,goal,ink-1u,doc)-a;
        } else if ink==1u {
            let added=goal.rgb-old.rgb*(1.0-weight);
            if (params.effect.y & 1u)!=0u {
                difference=vec4f(added*a.a-a.rgb*weight,0.0);
            } else {
                difference=vec4f(added-a.rgb*weight,weight*(1.0-a.a));
            }
        } else {
            difference=-a*weight;
        }
    }
    let first=visible(a,back);
    return Contact(first,visible(a+difference,back)-first);
}

fn project_cell(index:vec2i,block:i32)->Contact {
    let stride=i32(params.effect.z);
    let last=vec2i(params.document.zw)-vec2i(1);
    let origin=clamp(index,vec2i(0),last/block)*block;
    let low=vec2i(params.crop.xy);
    let high=low+vec2i(params.crop.zw)*stride-vec2i(1);
    // Outside the crop the overlay is identically zero. Repeat the outer
    // unchanged colour in that halo, never an edge of the live deposit.
    let stop=min(last,high);
    // block is always >= stride. At equality the loop reads exactly
    // one tap with unit weight. Avoid duplicating the full blend shader
    // in a second fast path (the DX12 software renderer can fail in it).
    var base=vec3f(0.0);
    var change=vec3f(0.0);
    for(var y=0;y<block;y+=stride) {
        for(var x=0;x<block;x+=stride) {
            let tap=contact_at(clamp(origin+vec2i(x,y),low,stop));
            base+=tap.before;
            change+=tap.delta;
        }
    }
    let weight=f32(stride*stride)/f32(block*block);
    return Contact(base*weight,change*weight);
}

fn between(a:Contact,b:Contact,t:f32)->Contact {
    return Contact(mix(a.before,b.before,t),mix(a.delta,b.delta,t));
}

fn project_contact(doc:vec2f)->Contact {
    let block=i32(max(params.reduction.x,params.effect.z));
    let uv=doc/f32(block)-vec2f(0.5);
    let p=vec2i(floor(uv));
    let t=fract(uv);
    // Keep a single call site for projection. Each site includes the full
    // blend program after shader translation. Tap order and interpolation
    // stay identical, including the one-sample shortcut at a texel centre.
    let count=select(4,1,all(t==vec2f(0.0)));
    var taps:array<Contact,4>;
    for(var i=0;i<count;i++) {
        let offset=vec2i(i & 1,i >> 1u);
        taps[i]=project_cell(p+offset,block);
    }
    if count==1 {return taps[0];}
    return between(between(taps[0],taps[1],t.x),between(taps[2],taps[3],t.x),t.y);
}

@fragment
fn fs_liquid(@builtin(position) pixel:vec4f) -> @location(0) vec4f {
    let local=pixel.xy-params.viewport.xy;
    let delta=local-params.document.xy;
    let m=params.basis;
    let doc=vec2f(delta.x*m.w-delta.y*m.z,delta.y*m.x-delta.x*m.y)/(m.x*m.w-m.y*m.z);
    let edge=min(doc,params.document.zw-doc);
    let clip=clamp(min(edge.x,edge.y)*params.mask.z+0.5,0.0,1.0);
    if clip<=0.0 {return vec4f(0.0);}
    let pair=project_contact(doc);
    if all(abs(pair.delta)<vec3f(1.0e-7)) {return vec4f(0.0);}
    let before=surface_color(clamp(pair.before,vec3f(0.0),vec3f(1.0)));
    let after=surface_color(clamp(pair.before+pair.delta,vec3f(0.0),vec3f(1.0)));
    return correction(before,after)*clip;
}
