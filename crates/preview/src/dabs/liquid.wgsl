// A is the worker's active-layer snapshot. B excludes both A and paper.
// D is a temporary signed difference from A after earlier drag impressions.
@group(2) @binding(0) var active_plane: texture_2d<u32>;
@group(2) @binding(1) var below_plane: texture_2d<u32>;
@group(2) @binding(2) var previous_delta: texture_2d<f32>;
@group(2) @binding(3) var soft_contacts: texture_2d<f32>;

fn contour(s:Impression) -> f32 {
    let delta=s.doc-s.a.xy;
    let r=vec2f(s.a.z,s.c.z);
    let len=s.drag.z;
    var dist=length(delta);
    var t=0.0;
    if len<=abs(r.y-r.x)+0.00001 {
        if r.y>r.x {
            t=1.0;
            dist=length(s.doc-s.c.xy);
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
    var mask=0.0;
    for(var i=first; i<end; i+=1) {
        let head=textureLoad(soft_contacts,vec2i(i,0),0);
        let local=(s.doc-head.xy)/head.z;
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

struct Layers {
    paint:vec4f,
    below:vec4f,
    delta:vec4f,
}

fn layers_at(q:vec2i) -> Layers {
    let j=crop_address(q);
    var delta=vec4f(0.0);
    if params.effect.x==2u {delta=textureLoad(fresh_map,j,0);}
    return Layers(substrate(active_plane,j),lower_at(j),delta);
}

fn interpolate(a:Layers,b:Layers,f:f32) -> Layers {
    return Layers(mix(a.paint,b.paint,f),mix(a.below,b.below,f),mix(a.delta,b.delta,f));
}

fn layers_at_doc(doc:vec2f) -> Layers {
    let p=(doc-params.crop.xy)/f32(params.effect.z)-vec2f(0.5);
    let q=vec2i(floor(p));
    let f=fract(p);
    let top=interpolate(layers_at(q),layers_at(q+vec2i(1,0)),f.x);
    let bottom=interpolate(layers_at(q+vec2i(0,1)),layers_at(q+vec2i(1,1)),f.x);
    return interpolate(top,bottom,f.y);
}

fn visible_color(a:vec4f,background:vec3f) -> vec3f {
    let rgb=a.rgb*params.base.a+background*(1.0-a.a*params.base.a);
    return surface_color(clamp(rgb,vec3f(0.0),vec3f(1.0)));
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
    let output=composite(prior,word_color(deposit),WORD,mode,vec2u(max(doc,vec2f(0.0))));
    let alpha=select(f32(output.a)/ONE,base.a,locked);
    return vec4f(vec3f(output.rgb)*(alpha/ONE),alpha);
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
    let layers=layers_at_doc(doc);
    var a=layers.paint;
    var difference=layers.delta;
    if params.effect.x!=2u {
        let uv=local/params.viewport.zw;
        let q=vec2i(clamp(uv*params.mask.xy,vec2f(0.0),params.mask.xy-vec2f(1.0)));
        let fresh=textureLoad(fresh_map,q,0);
        if fresh.a<=0.0 {return vec4f(0.0);}
        let cap=params.style.y;
        var old=vec4f(0.0);
        if params.flags.w!=0u {old=textureLoad(prior_map,q,0)*cap;}
        var goal=fresh*cap+old*(1.0-fresh.a);
        if params.effect.x==4u {goal=max(old,fresh*cap);}
        let weight=clamp((goal.a-old.a)/max(1.0-old.a,1.0e-7),0.0,1.0);
        let ink=params.effect.y>>8u;
        if ink>1u {
            a=mounted_ink(layers.paint,old,ink-1u,doc);
            difference=mounted_ink(layers.paint,goal,ink-1u,doc)-a;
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
    if all(abs(difference)<vec4f(1.0e-7)) {return vec4f(0.0);}
    let back=layers.below.rgb+params.base.rgb*(1.0-layers.below.a);
    return correction(visible_color(a,back),visible_color(a+difference,back))*clip;
}
