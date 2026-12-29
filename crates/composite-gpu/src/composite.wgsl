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

@vertex
fn tile_vertex(@builtin(vertex_index) i:u32,@location(0) stack:vec4u,
               @location(1) place:vec4u,@location(2) size:vec2u)->Job {
    let pos=vec2f(place.xy)+corner(i)*f32(place.z);
    return Job(project(pos/f32(PAGE)),stack,place,size);
}

fn source_at(slot:u32,offset:vec2u)->vec4u {
    let a=address(slot,EDGE);
    return textureLoad(sources,vec2i(a.xy+offset),i32(a.z),0);
}

fn flatten(stack:vec4u,point:vec2u)->vec4u {
    let offset=point-stack.xy;
    var pixel=vec4u(0u);
    var base_alpha=0u;
    for(var index=stack.z;index<stack.w;index+=1u) {
        let fields=textureLoad(metadata,vec2i(i32(index),0),0);
        let mode=fields.z & 255u;
        let clip=(fields.z & 256u)!=0u;
        var opacity=fields.z>>16u;
        if clip && base_alpha==0u {continue;}
        let density=fields.w>>16u;
        if density!=0u {
            var alpha=fields.w & WORD;
            if fields.y!=0xffffffffu {
                alpha=source_at(fields.y,offset).a;
            }
            let mask=WORD-product(WORD-alpha,density);
            opacity=product(opacity,mask);
        }
        let src=source_at(fields.x,offset);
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
