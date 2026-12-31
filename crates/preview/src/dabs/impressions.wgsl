// Geometry uses document pixels, including when the paper is mirrored.
struct Params {
    viewport: vec4f,    // Physical viewport origin and extent
    basis: vec4f,       // Physical x and y axes per document pixel
    document: vec4f,    // Document origin relative to viewport, width, height
    style: vec4f,       // Filter width, opacity ceiling, dual strength, grain
    pattern: vec4f,     // Document-space texture coordinate transform
    flags: vec4u,       // Grain seed, dual mode, sRGB, has confirmed deposit
    mask: vec4f,        // Active target dimensions, physical scale, dynamic opacity
    crop: vec4f,        // Confirmed crop origin in the document, extent in texels
    base: vec4f,        // Paper RGB and active layer gain
    effect: vec4u,      // Tool, substrate flags, crop stride, contact flags
    reduction: vec4u,   // Projection cell side in document pixels
}
@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var primary_map: texture_2d<u32>;
@group(1) @binding(1) var secondary_map: texture_2d<u32>;
@group(1) @binding(2) var pattern_map: texture_2d<u32>;
@group(1) @binding(3) var fresh_map: texture_2d<f32>;
@group(1) @binding(4) var prior_map: texture_2d<f32>;
@group(1) @binding(5) var peak_map: texture_2d<f32>;
@group(1) @binding(6) var old_peak_map: texture_2d<f32>;

struct Impression {
    @builtin(position) position: vec4f,
    @location(0) doc: vec2f,
    @location(1) @interpolate(flat) a: vec4f,
    @location(2) @interpolate(flat) b: vec4f,
    @location(3) @interpolate(flat) c: vec4f,
    @location(4) @interpolate(flat) d: vec4f,
    @location(5) @interpolate(flat) ink: vec4f,
    @location(6) @interpolate(flat) options: vec4f,
    @location(7) @interpolate(flat) drag: vec4f,
}

fn corner(i:u32) -> vec2f {
    return vec2f(f32(i & 1u), f32(i >> 1u));
}

fn clip_position(uv:vec2f) -> vec4f {
    return vec4f(uv * vec2f(2.0,-2.0) + vec2f(-1.0,1.0),0.0,1.0);
}

@vertex
fn vs_dab(@builtin(vertex_index) i:u32,
          @location(0) a:vec4f, @location(1) b:vec4f,
          @location(2) c:vec4f, @location(3) d:vec4f,
          @location(4) ink:vec4f, @location(5) options:vec4f,
          @location(6) drag:vec4f) -> Impression {
    let xy = (corner(i)*2.0-vec2f(1.0)) * (a.zw+vec2f(params.style.x));
    var p = a.xy + b.xy*xy.x + vec2f(-b.y,b.x)*xy.y;
    if options.x==6.0 {
        let padding=params.style.x;
        let high=max(a.z,c.z)+padding;
        let lo=vec2f(min(-a.z,drag.z-c.z)-padding,-high);
        let hi=vec2f(max(a.z,drag.z+c.z)+padding,high);
        let uv=mix(lo,hi,corner(i));
        p=a.xy+drag.xy*uv.x+vec2f(-drag.y,drag.x)*uv.y;
    }
    let pixel = params.document.xy + params.basis.xy*p.x + params.basis.zw*p.y;
    var uv=pixel/params.viewport.zw;
    if params.effect.x!=0u {
        uv=(p-params.crop.xy)/(params.crop.zw*f32(params.effect.z));
    }
    return Impression(clip_position(uv),p,a,b,c,d,ink,options,drag);
}

// Input planes are integer UNORM16. Filtering RGB after alpha weighting
// prevents tinted edges around transparent parts of a multicolour tip.
fn texel(t:texture_2d<u32>, at:vec2i) -> vec4f {
    let value = vec4f(textureLoad(t,at,0)) / 65535.0;
    return vec4f(value.yzw*value.x,value.x);
}

fn sample_plane(t:texture_2d<u32>, uv:vec2f, tiled:bool) -> vec4f {
    let dims = vec2i(textureDimensions(t));
    let st = select(uv,fract(uv),tiled)*vec2f(dims)-vec2f(0.5);
    let f = fract(st);
    let base = vec2i(floor(st));
    var lo = clamp(base,vec2i(0),dims-vec2i(1));
    var hi = clamp(base+vec2i(1),vec2i(0),dims-vec2i(1));
    if tiled {
        lo = (base+dims)%dims;
        hi = (lo+vec2i(1))%dims;
    }
    let top = mix(texel(t,lo),texel(t,vec2i(hi.x,lo.y)),f.x);
    let bottom = mix(texel(t,vec2i(lo.x,hi.y)),texel(t,hi),f.x);
    return mix(top,bottom,f.y);
}

fn footprint(p:vec2f, shape:f32, box_:vec4f, style:vec4f, t:texture_2d<u32>, fine:bool) -> vec4f {
    let delta = p-box_.xy;
    let inv = vec2f(1.0)/box_.zw;
    let local = vec2f(dot(delta,style.xy),dot(delta,vec2f(-style.y,style.x))) * inv;
    let q = abs(local);
    let half_width = 0.5*params.style.x;
    var dist = max(q.x,q.y);
    var edge = half_width*select(inv.y,inv.x,q.x>q.y);
    if shape==0.0 {
        dist=length(q);
        if fine && style.z<0.995 {
            let start=min(style.z,0.98);
            let k=clamp((dist-start)/(1.0-start),0.0,1.0);
            let soft=select((1.0-k)*(131.0/(255.0*0.52)),1.0-k*(124.0/(255.0*0.48)),k<0.48);
            return vec4f(0.0,0.0,0.0,style.w*soft);
        }
        edge=half_width*length(q*inv)/max(dist,1.0e-8);
    } else if shape==2.0 {
        dist=q.x+q.y;
        edge=half_width*length(inv);
    } else if shape==3.0 {
        return vec4f(0.0,0.0,0.0,select(0.0,style.w,all(q<vec2f(1.0))));
    }
    // style.z is hardness for analytic tips. For sampled tips it is
    // 1 + mirrorX + 2*mirrorY, with the same edge on every orientation.
    let inner = max(min(style.z,1.0)-edge,0.0);
    let outer = 1.0+edge;
    let opacity = style.w*clamp((outer-dist)/max(outer-inner,1.0e-7),0.0,1.0);
    if shape>=4.0 && opacity>0.0 {
        let axes = vec2f(select(1.0,-1.0,style.z==2.0 || style.z==4.0),
                         select(1.0,-1.0,style.z>=3.0));
        return opacity*sample_plane(t,(local*axes+vec2f(1.0))*0.5,false);
    }
    return vec4f(0.0,0.0,0.0,opacity);
}

fn dual(a:f32,b:f32) -> f32 {
    if a<=0.0 || b<=0.0 { return 0.0; }
    let complement = (1.0-b)*(1.0-b);
    switch params.flags.y {
        case 1u: { return min(a,b); }
        case 2u: { return max(0.0,a+b-1.0); }
        case 3u: { return max(0.0,a-b); }
        case 4u: { return a*(1.0-complement); }
        case 5u: { return a*select(1.0-2.0*complement,2.0*b*b,b<0.5); }
        case 6u: { return a*sqrt(b); }
        case 7u: { return select(0.0,a,a+b>=1.0); }
        default: { return a*b; }
    }
}

fn grain(p:vec2f) -> f32 {
    let point = vec2u(max(p,vec2f(0.0)));
    var bits = (point.x*0x85ebca6bu) ^ (point.y*0x9e3779b9u) ^ params.flags.x;
    bits = (bits ^ (bits>>16u))*0x7feb352du;
    bits = (bits ^ (bits>>15u))*0x846ca68bu;
    return f32(bits>>8u)/16777216.0;
}

fn paper_gain(p:vec2f,strength:f32) -> f32 {
    let uv=vec2f(dot(p,params.pattern.xy),dot(p,params.pattern.zw));
    var paper=sample_plane(pattern_map,uv,true).a;
    let encoded=params.effect.w>>1u;
    if encoded!=0u {
        let depth=f32(encoded-1u)/65535.0;
        paper=clamp((paper-depth*0.23)/max(0.15,1.0-depth*0.57),0.0,1.0);
    }
    return 1.0-strength*(1.0-paper);
}

// A document crop has a known texel grid. Recover its exact centres
// instead of interpolating coordinates across each small dab triangle.
// Both the pigment and peak passes must hit the same edge samples.
fn sample_point(input:Impression) -> vec2f {
    if params.effect.x==0u {return input.doc;}
    return params.crop.xy+input.position.xy*f32(params.effect.z);
}

fn paint_amount(input:Impression) -> vec4f {
    var p = sample_point(input);
    if input.options.x==3.0 { p=floor(p)+vec2f(0.5); }
    let fine=(params.effect.w & 1u)!=0u;
    let first = footprint(p,input.options.x,input.a,input.b,primary_map,fine);
    if first.a<=0.0 {return vec4f(0.0);}
    var ink = input.ink.rgb;
    if input.options.x==5.0 { ink=first.rgb/first.a; }
    var a = first.a*(1.0-input.options.z*(1.0-first.a));
    if fine && input.options.z>0.0 {
        a=max(0.0,first.a-input.options.z*input.b.w)/max(0.04,1.0-input.options.z);
    }
    if params.style.z>0.0 {
        let b=footprint(p,input.options.y,input.c,input.d,secondary_map,false).a;
        a=mix(a,dual(a,b),params.style.z);
    }
    if input.options.w>0.0 && (params.effect.w<2u || params.effect.x==2u) {
        a*=paper_gain(p,input.options.w);
    }
    if params.style.w>0.0 { a*=1.0-params.style.w*grain(p); }
    a*=input.ink.a;
    return vec4f(ink*a,a);
}

@fragment
fn fs_dab(input:Impression) -> @location(0) vec4f {
    if input.options.x==6.0 {return vec4f(input.options.yzw,1.0)*contour(input);}
    return paint_amount(input);
}

// Flow accumulates with source-over. The opacity limit uses a separate
// maximum pass and is updated only by footprints with nonzero coverage.
@fragment
fn fs_peak(input:Impression) -> @location(0) f32 {
    let amount=paint_amount(input).a;
    if amount<=0.0 || ((params.effect.w & 1u)==0u && amount<0.5/65535.0) { return 0.0; }
    var cap=input.drag.x;
    if params.effect.w>=2u && input.options.w>0.0 {
        var p=sample_point(input);
        if input.options.x==3.0 {p=floor(p)+vec2f(0.5);}
        cap*=paper_gain(p,input.options.w);
    }
    return cap;
}

struct InkGrowth {
    previous: vec4f,
    goal: vec4f,
}

fn accumulate_ink(q:vec2i,fresh:vec4f,cap:f32) -> InkGrowth {
    var before=vec4f(0.0);
    if params.flags.w!=0u {
        before=textureLoad(prior_map,q,0);
    }
    if params.mask.w==0.0 {
        let old=before*cap;
        return InkGrowth(old,fresh*cap+old*(1.0-fresh.a));
    }
    var prior=0.0;
    if params.flags.w!=0u {prior=textureLoad(old_peak_map,q,0).r;}
    let ceiling=max(prior,textureLoad(peak_map,q,0).r);
    let total=fresh+before*(1.0-fresh.a);
    return InkGrowth(before*(cap*prior),total*(cap*ceiling));
}

@vertex
fn vs_present(@builtin(vertex_index) i:u32) -> @builtin(position) vec4f {
    return clip_position(corner(i));
}

fn surface_color(value:vec3f) -> vec3f {
    if params.flags.z==0u { return value; }
    return select(pow((value+vec3f(0.055))/1.055,vec3f(2.4)),value/12.92,value<=vec3f(0.04045));
}

@fragment
fn fs_present(@builtin(position) pixel:vec4f) -> @location(0) vec4f {
    let local = pixel.xy-params.viewport.xy;
    let delta = local-params.document.xy;
    let m = params.basis;
    let doc = vec2f(delta.x*m.w-delta.y*m.z,delta.y*m.x-delta.x*m.y)/(m.x*m.w-m.y*m.z);
    let border = min(doc,params.document.zw-doc);
    let clip = clamp(min(border.x,border.y)*params.mask.z+0.5,0.0,1.0);
    if clip<=0.0 {return vec4f(0.0);}
    let pos = vec2i(clamp(local/params.viewport.zw*params.mask.xy,vec2f(0.0),params.mask.xy-vec2f(1.0)));
    let fresh = textureLoad(fresh_map,pos,0);
    if fresh.a<=0.0 {return vec4f(0.0);}
    let cap = params.style.y*clip;
    if params.flags.w==0u && params.mask.w==0.0 {
        return vec4f(surface_color(fresh.rgb*cap),fresh.a*cap);
    }
    // Source-over deposits accumulate flow before the stroke-opacity cap.
    // Solve for only the additional overlay above the already visible crop.
    let change=accumulate_ink(pos,fresh,cap);
    let old=change.previous;
    let goal=change.goal;
    let alpha = clamp((goal.a-old.a)/max(1.0-old.a,1.0e-7),0.0,1.0);
    let color = surface_color(goal.rgb)-surface_color(old.rgb)*(1.0-alpha);
    return vec4f(max(color,vec3f(0.0)),alpha);
}
