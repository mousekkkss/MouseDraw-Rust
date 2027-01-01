const PAGE:u32=512u;
const EDGE:u32=128u;

@group(0) @binding(0) var sources:texture_2d_array<u32>;
@group(0) @binding(1) var metadata:texture_2d<u32>;

fn corner(index:u32)->vec2f {
    return vec2f(f32(index&1u),f32(index>>1u));
}

fn project(uv:vec2f)->vec4f {
    return vec4f(uv*vec2f(2.0,-2.0)+vec2f(-1.0,1.0),0.0,1.0);
}

// Maps a linear slot to its atlas page. Tiles never span two pages.
fn address(slot:u32,side:u32)->vec3u {
    let width=PAGE/side;
    return vec3u(slot%width*side,(slot/width)%width*side,slot/(width*width));
}

struct Job {
    @builtin(position) position:vec4f,
    @location(0) @interpolate(flat) stack:vec4u,
    @location(1) @interpolate(flat) place:vec4u,
    @location(2) @interpolate(flat) size:vec2u,
}

// The four 8-bit bounds are in overview cells. Keep the original
// atlas origin in the fragment input for source addressing.
fn extent(place:vec4u,i:u32)->vec2f {
    let lo=vec2u(place.z & 255u,(place.z>>8u) & 255u);
    let hi=vec2u((place.z>>16u) & 255u,place.z>>24u);
    return vec2f(lo)+corner(i)*vec2f(hi-lo);
}

@vertex
fn tile_vertex(@builtin(vertex_index) i:u32,@location(0) stack:vec4u,
               @location(1) place:vec4u,@location(2) size:vec2u)->Job {
    let pos=vec2f(place.xy)+extent(place,i);
    return Job(project(pos/f32(PAGE)),stack,place,size);
}

fn source_at(slot:u32,offset:vec2u)->vec4u {
    let a=address(slot,EDGE);
    return textureLoad(sources,vec2i(a.xy+offset),i32(a.z),0);
}

// Bit 15 replaces source addresses with an exact constant colour. The
// CPU has already multiplied in the constant mask and vector coverage.
fn paint_at(fields:vec4u,offset:vec2u)->vec4u {
    if (fields.z & 32768u)!=0u {
        return vec4u(fields.x & WORD,fields.x>>16u,fields.y & WORD,fields.y>>16u);
    }
    return source_at(fields.x & WORD,offset);
}

fn opacity_at(fields:vec4u,offset:vec2u)->u32 {
    var opacity=fields.z>>16u;
    if (fields.z & 32768u)!=0u {return opacity;}
    let density=fields.w>>16u;
    if density!=0u {
        var alpha=fields.w & WORD;
        let raster=fields.y & WORD;
        if raster!=WORD {alpha=source_at(raster,offset).a;}
        opacity=product(opacity,WORD-product(WORD-alpha,density));
    }
    let vector=fields.x>>16u;
    if vector!=WORD {return product(opacity,source_at(vector,offset).a);}
    let fallback=fields.y>>16u;
    if fallback==WORD {return opacity;}
    return product(opacity,fallback);
}

fn map_word(code:u32,pages:vec4u)->vec4u {
    let offset=vec2u(code%EDGE,(code/EDGE)%EDGE);
    return source_at(pages[code/(EDGE*EDGE)],offset);
}

// Code 257 uses all four columns at full coverage. RGB-only operations
// preserve alpha and their interpolation fits u32 even at 65535.
fn adjust_backdrop(pixel:vec4u,fields:vec4u,opacity:u32,point:vec2u,record:u32)->vec4u {
    if pixel.a==0u || opacity==0u {return pixel;}
    let param=fields.x & WORD;
    var rgb=vec3u(WORD)-pixel.rgb;
    if param>=256u {
        let pages=textureLoad(metadata,vec2i(i32(record),0),0);
        rgb=vec3u(map_word(pixel.r,pages).r,map_word(pixel.g,pages).g,map_word(pixel.b,pages).b);
        if param==257u {return vec4u(rgb,map_word(pixel.a,pages).a);}
    } else if param>=2u {
        let steps=param-1u;
        let bin=(pixel.rgb*steps+vec3u(32767u))/vec3u(WORD);
        rgb=(bin*WORD+vec3u(steps/2u))/vec3u(steps);
    }
    let mode=fields.z & 255u;
    if mode!=0u {
        let result=composite(vec4u(pixel.rgb,WORD),vec4u(rgb,WORD),opacity,mode,point);
        return vec4u(result.rgb,pixel.a);
    }
    let total=pixel.rgb*(WORD-opacity)+rgb*opacity;
    return vec4u((total+vec3u(32767u))/vec3u(WORD),pixel.a);
}

fn flatten(stack:vec4u,point:vec2u)->vec4u {
    let offset=point-stack.xy;
    var pixel=vec4u(0u);
    var base_alpha=0u;
    for(var index=stack.z;index<stack.w;index+=1u) {
        let fields=textureLoad(metadata,vec2i(i32(index),0),0);
        let mode=fields.z & 255u;
        let clip=(fields.z & 256u)!=0u;
        // Advance past the page addresses even for a completely clipped pixel.
        if (fields.z & 16384u)!=0u && (fields.x & WORD)>=256u {index+=1u;}
        if clip && base_alpha==0u {continue;}
        var opacity=opacity_at(fields,offset);
        if (fields.z & 16384u)!=0u {
            if clip {opacity=product(opacity,base_alpha);}
            else {base_alpha=product(pixel.a,opacity);}
            pixel=adjust_backdrop(pixel,fields,opacity,point,index);
            continue;
        }
        let src=paint_at(fields,offset);
        if clip {
            opacity=product(opacity,base_alpha);
        } else {
            base_alpha=product(src.a,opacity);
        }
        pixel=composite(pixel,src,opacity,mode,point);
    }
    return pixel;
}

@fragment
fn tile_fragment(job:Job)->@location(0) vec4u {
    let offset=vec2u(job.position.xy)-job.place.xy;
    let block=job.place.w;
    let start=job.stack.xy+offset*block;
    let last=job.size-vec2u(1u);
    if block==1u {return flatten(job.stack,min(start,last));}
    // Reduce the final image rather than individual layers. A fine line
    // remains visible when zooming out, including under a partial mask.
    var total=vec4f(0.0);
    for(var y=0u;y<block;y+=1u) {
        for(var x=0u;x<block;x+=1u) {
            let p=min(start+vec2u(x,y),last);
            let color=vec4f(flatten(job.stack,p))/ONE;
            total+=vec4f(color.rgb*color.a,color.a);
        }
    }
    if total.a==0.0 {return vec4u(0u);}
    return encode(vec4f(total.rgb/total.a,total.a/f32(block*block)));
}

// Deep minification uses a separate native-resolution page. A fragment
// never has to evaluate 128 × 128 independent layer stacks serially.
@group(0) @binding(5) var overview:texture_2d<u32>;

@vertex
fn native_vertex(@builtin(vertex_index) i:u32,@builtin(instance_index) n:u32,
                 @location(0) stack:vec4u,@location(1) place:vec4u,@location(2) size:vec2u)->Job {
    let xy=address(n,EDGE).xy;
    let pos=vec2f(xy)+extent(place,i)*f32(place.w);
    return Job(project(pos/f32(PAGE)),stack,vec4u(xy,EDGE,1u),size);
}

@fragment
fn native_fragment(job:Job)->@location(0) vec4u {
    let local=vec2u(job.position.xy)-job.place.xy;
    return flatten(job.stack,min(job.stack.xy+local,job.size-vec2u(1u)));
}

struct OverviewQuad {
    @builtin(position) position:vec4f,
    @location(0) @interpolate(flat) origin:vec2u,
    @location(1) @interpolate(flat) destination:vec4u,
}

@vertex
fn reduce_vertex(@builtin(vertex_index) i:u32,@builtin(instance_index) n:u32,
                 @location(1) place:vec4u)->OverviewQuad {
    let pos=vec2f(place.xy)+extent(place,i);
    return OverviewQuad(project(pos/f32(PAGE)),address(n,EDGE).xy,place);
}

@fragment
fn reduce_fragment(q:OverviewQuad)->@location(0) vec4u {
    let block=q.destination.w;
    let local=vec2u(q.position.xy)-q.destination.xy;
    let origin=q.origin+local*block;
    var sum=vec4f(0.0);
    for(var y=0u;y<block;y+=1u) {
        for(var x=0u;x<block;x+=1u) {
            let xy=vec2i(origin+vec2u(x,y));
            let c=vec4f(textureLoad(overview,xy,0))/ONE;
            sum+=vec4f(c.rgb*c.a,c.a);
        }
    }
    if sum.a==0.0 {return vec4u(0u);}
    return encode(vec4f(sum.rgb/sum.a,sum.a/f32(block*block)));
}

// A native normal raster over transparent black needs exactly one
// 16-bit opacity product before the usual row-major associated sum.
// Handle the original raster/vector coverage and partial canvas edges
// identically to the full native pass. Never average separate layers.
@fragment
fn raster_fragment(job:Job)->@location(0) vec4u {
    let local=vec2u(job.position.xy)-job.place.xy;
    let block=job.place.w;
    let start=job.stack.xy+local*block;
    let last=job.size-vec2u(1u);
    let fields=textureLoad(metadata,vec2i(i32(job.stack.z),0),0);
    var sum=vec4f(0.0);
    for(var y=0u;y<block;y+=1u) {
        for(var x=0u;x<block;x+=1u) {
            let offset=min(start+vec2u(x,y),last)-job.stack.xy;
            let src=paint_at(fields,offset);
            let alpha=product(src.a,opacity_at(fields,offset));
            let c=vec4f(vec4u(src.rgb,alpha))/ONE;
            sum+=vec4f(c.rgb*c.a,c.a);
        }
    }
    if sum.a==0.0 {return vec4u(0u);}
    return encode(vec4f(sum.rgb/sum.a,sum.a/f32(block*block)));
}
