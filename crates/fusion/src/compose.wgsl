// Packed 16-bit arithmetic throughout the stack. No conversion to an
// 8-bit render target until every overlapping box has been composited.
@group(0) @binding(0) var<storage,read> bases:array<vec2<u32>>;
@group(0) @binding(1) var<storage,read> cells:array<vec4<u32>>;
@group(0) @binding(2) var<storage,read> table:array<u32>;

@vertex
fn fullscreen(@builtin(vertex_index) id:u32)->@builtin(position) vec4<f32> {
    let x=f32((id << 1u) & 2u);
    let y=f32(id & 2u);
    return vec4<f32>(x*2.0-1.0,1.0-y*2.0,0.0,1.0);
}

fn rgba(c:vec2<u32>)->vec4<u32>{
    return vec4<u32>(c.x & 65535u,c.x >> 16u,c.y & 65535u,c.y >> 16u);
}
fn scale16(a:u32,b:u32)->u32{return (a*b+32767u)/65535u;}
fn associated(a:vec4<u32>,b:vec4<u32>,keep:u32,add:u32)->vec4<u32>{
    let alpha=keep+add;
    if alpha==0u{return vec4<u32>(0u);}
    let rgb=(a.rgb*keep+b.rgb*add+vec3<u32>(alpha/2u))/vec3<u32>(alpha);
    return vec4<u32>(rgb,alpha);
}
fn combine(a:vec4<u32>,b:vec4<u32>,t:u32,replace:bool)->vec4<u32>{
    if t==0u{return a;}
    if replace && all(a==b){return a;}
    if replace && t==65535u{return b;}
    let add=scale16(b.a,t);
    if !replace && add==0u{return a;}
    let keep=scale16(a.a,65535u-select(add,t,replace));
    return associated(a,b,keep,add);
}
fn shift16(c:u32,d:u32,t:u32)->u32{
    if d<32768u{return min(65535u,c+scale16(d,t));}
    let sub=scale16(65536u-d,t);
    return c-min(c,sub);
}
fn apply_cell(dst:vec4<u32>,x:u32,y:u32,i:u32)->vec4<u32>{
    let x0=table[i];
    let y0=table[i+1u];
    let w=table[i+2u];
    let h=table[i+3u];
    if x<x0 || y<y0 || x>=x0+w || y>=y0+h{return dst;}
    let settings=table[i+7u];
    let opacity=settings & 65535u;
    if opacity==0u{return dst;}
    let offset=(y-y0)*w+(x-x0);
    let filtered=(settings & 262144u)!=0u;
    let protected_pixels=(settings & 65536u)!=0u && table[i+5u]!=0xffffffffu;
    var raw=cells[table[i+4u]+offset];
    if filtered && protected_pixels{raw=cells[table[i+5u]+offset];}
    var src=rgba(raw.xy);
    if (raw.z & 65535u)==32768u{return combine(dst,src,opacity,false);}
    let axis=table[i+6u];
    let u=table[axis+x-x0];
    let v=table[axis+w+y-y0];
    let edge=scale16(u & 65535u,v & 65535u);
    let amount=scale16(edge,scale16(raw.w >> 16u,opacity));
    var ink=vec4<u32>(0u);
    let edits=table[i+8u];
    if edits!=0xffffffffu{
        let pair=cells[edits+offset/2u];
        ink=rgba(select(pair.xy,pair.zw,(offset & 1u)!=0u));
    }
    if amount==0u{return combine(dst,ink,opacity,false);}
    let wgt=max(u,v) >> 16u;
    if wgt!=0u && src.a!=0u{
        src.r=shift16(src.r,raw.z & 65535u,wgt);
        src.g=shift16(src.g,raw.z >> 16u,wgt);
        src.b=shift16(src.b,raw.w & 65535u,wgt);
    }
    if !filtered && protected_pixels{
        let locked=cells[table[i+5u]+offset];
        src=combine(src,rgba(locked.xy),locked.w >> 16u,true);
    }
    let replace=(settings & 131072u)!=0u;
    if ink.a==0u{return combine(dst,src,amount,replace);}
    let normal=scale16(src.a,amount);
    let used=select(normal,amount,replace);
    let manual=min(scale16(ink.a,opacity),65535u-used);
    let mixed=associated(src,ink,normal,manual);
    return associated(dst,mixed,scale16(dst.a,65535u-used-manual),mixed.a);
}

@fragment
fn preview(@builtin(position) pos:vec4<f32>)->@location(0) vec4<f32>{
    let x=u32(pos.x);
    let y=u32(pos.y);
    var result=rgba(bases[y*table[0u]+x]);
    if x>=table[1u]{
        for(var j=0u;j<table[2u];j++){
            result=apply_cell(result,x,y,4u+9u*j);
        }
    }
    let c=(result+vec4<u32>(128u))/vec4<u32>(257u);
    let rgb=(c.rgb*c.a+vec3<u32>(127u))/vec3<u32>(255u);
    return vec4<f32>(vec4<u32>(rgb,c.a))/255.0;
}
