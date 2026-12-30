// Interpolate between the inherited backdrop and the group result in
// premultiplied space. The alpha weights always sum to at most 65535².
fn crossfade(backdrop:vec4u,after:vec4u,opacity:u32)->vec4u {
    if opacity==0u || all(backdrop==after) {return backdrop;}
    if opacity==WORD {return after;}
    let low=backdrop.a*(WORD-opacity);
    let high=after.a*opacity;
    let weight=low+high;
    if weight==0u {return backdrop;}
    let rgb=(vec3f(backdrop.rgb)*f32(low)+vec3f(after.rgb)*f32(high))/f32(weight);
    return vec4u(vec3u(rgb+vec3f(0.5)),(weight+32767u)/WORD);
}

// A dedicated pipeline keeps the group stack out of the common flat
// brush/compositing path. Both vertex entry points rasterize one fragment
// per native document pixel here. Minification happens after composition.
@fragment
fn group_fragment(job:Job)->@location(0) vec4u {
    let stack=job.stack;
    let local=vec2u(job.position.xy)-job.place.xy;
    let point=min(stack.xy+local,job.size-vec2u(1u));
    let offset=point-stack.xy;
    var parents:array<vec4u,8>;
    var clip_bases:array<u32,8>;
    var saved=vec4u(0u);
    var depth=0u;
    var pixel=vec4u(0u);
    var base_alpha=0u;
    for(var index=stack.z;index<stack.w;index+=1u) {
        let fields=textureLoad(metadata,vec2i(i32(index),0),0);
        let op=fields.z;
        let through=(op & 2048u)!=0u;
        if (op & 512u)!=0u {
            if depth>=8u {return vec4u(0u);}
            parents[depth]=pixel;
            clip_bases[depth]=base_alpha;
            depth+=1u;
            if !through {pixel=vec4u(0u);}
            base_alpha=0u;
            continue;
        }
        if (op & 4096u)!=0u {
            // Re-evaluate the children against transparent black for a
            // clipping matte independent of any inherited backdrop.
            saved=pixel;
            pixel=vec4u(0u);
            base_alpha=0u;
            continue;
        }
        if (op & 16384u)!=0u {
            if (fields.x & WORD)==256u {index+=1u;}
            var factor=opacity_at(fields,offset);
            if (op & 256u)!=0u {factor=product(factor,base_alpha);}
            else {base_alpha=product(pixel.a,factor);}
            pixel=adjust_backdrop(pixel,fields,factor,point,index);
            continue;
        }
        var src=vec4u(0u);
        var isolated_alpha=0u;
        if (op & 1024u)!=0u {
            if depth==0u {return vec4u(0u);}
            depth-=1u;
            src=select(pixel,saved,(op & 8192u)!=0u);
            isolated_alpha=pixel.a;
            pixel=parents[depth];
            base_alpha=clip_bases[depth];
        } else {
            src=source_at(fields.x & WORD,offset);
            isolated_alpha=src.a;
        }
        var opacity=opacity_at(fields,offset);
        if (op & 256u)!=0u {
            opacity=product(opacity,base_alpha);
        } else {
            base_alpha=product(isolated_alpha,opacity);
        }
        if through {
            pixel=crossfade(pixel,src,opacity);
        } else {
            pixel=composite(pixel,src,opacity,op & 255u,point);
        }
    }
    return pixel;
}
