// Straight RGBA16 at layer boundaries. Arithmetic within a blend uses the
// unrounded opacity product. Masks and clip chains use normalized integers.
const WORD:u32=65535u;
const ONE:f32=65535.0;

fn product(a:u32,b:u32)->u32 {
    return (a*b+32767u)/WORD;
}

fn encode(value:vec4f)->vec4u {
    return vec4u(clamp(value*ONE+vec4f(0.5),vec4f(0.0),vec4f(ONE)));
}

// Work in 16-bit units until the division. Subtracting two values close
// to 1.0 after normalization would lose precision in near-white highlights.
fn burn(bottom:vec3f,top:vec3f)->vec3f {
    return max(vec3f(0.0),vec3f(1.0)-(vec3f(ONE)-bottom)/max(vec3f(1.0e-12),top));
}

fn dodge(bottom:vec3f,top:vec3f)->vec3f {
    return min(vec3f(1.0),bottom/max(vec3f(1.0e-12),vec3f(ONE)-top));
}

fn hard(bottom:vec3f,top:vec3f)->vec3f {
    let white=vec3f(1.0);
    return select(2.0*bottom*top,white-2.0*(white-bottom)*(white-top),top>vec3f(0.5));
}

fn vivid(bottom:vec3f,top:vec3f)->vec3f {
    return select(burn(bottom,top*2.0),dodge(bottom,top*2.0-vec3f(ONE)),top>=vec3f(32768.0));
}

fn soft(bottom:vec3f,top:vec3f)->vec3f {
    let white=vec3f(1.0);
    let contrast=top*2.0-white;
    let curved=bottom*(vec3f(4.0)+bottom*(16.0*bottom-vec3f(12.0)));
    let raised=select(curved,sqrt(bottom),bottom>vec3f(0.25));
    return bottom+contrast*select(bottom*(white-bottom),raised-bottom,top>vec3f(0.5));
}

fn luma(c:vec3f)->f32 {
    return dot(c,vec3f(0.30,0.59,0.11));
}

fn minimum(c:vec3f)->f32 {
    return min(c.r,min(c.g,c.b));
}

fn maximum(c:vec3f)->f32 {
    return max(c.r,max(c.g,c.b));
}

fn transfer_saturation(c:vec3f,reference:vec3f)->vec3f {
    let origin=minimum(c);
    let span=maximum(c)-origin;
    let width=(maximum(reference)-minimum(reference))/ONE;
    return (c-vec3f(origin))*(width/max(span,1.0e-12));
}

// W3C non-separable modes preserve luminance when adjusting the gamut.
fn transfer_luma(c:vec3f,level:f32)->vec3f {
    let balanced=c+vec3f(level-luma(c));
    let lo=minimum(balanced);
    let hi=maximum(balanced);
    var gain=1.0;
    if lo<0.0 {
        gain=level/(level-lo);
    } else if hi>1.0 {
        gain=(1.0-level)/(hi-level);
    }
    return vec3f(level)+(balanced-vec3f(level))*gain;
}

fn intersection(mode:u32,base:vec3f,paint:vec3f)->vec3f {
    let b=base/ONE;
    let s=paint/ONE;
    let white=vec3f(1.0);
    let black=vec3f(0.0);
    switch mode {
        case 2u: {return min(b,s);}
        case 3u: {return b*s;}
        case 4u: {return burn(base,paint);}
        case 5u: {return max(b+s-white,black);}
        case 6u: {return select(b,s,dot(paint-base,vec3f(30.0,59.0,11.0))<0.0);}
        case 7u: {return max(b,s);}
        case 8u: {return white-(white-b)*(white-s);}
        case 9u: {return dodge(base,paint);}
        case 10u: {return min(b+s,white);}
        case 11u: {return select(b,s,dot(paint-base,vec3f(30.0,59.0,11.0))>0.0);}
        case 12u: {return hard(s,b);}
        case 13u: {return soft(b,s);}
        case 14u: {return hard(b,s);}
        case 15u: {return vivid(base,paint);}
        case 16u: {return clamp(b+2.0*s-white,black,white);}
        case 17u: {return clamp(b,max(2.0*s-white,black),min(2.0*s,white));}
        case 18u: {
            let high=select(black,white,base+paint>=vec3f(ONE));
            return select(black,high,base>black);
        }
        case 19u: {return abs(b-s);}
        case 20u: {return b+s-2.0*b*s;}
        case 21u: {return max(black,b-s);}
        case 22u: {return select(min(white,b/max(s,vec3f(1.0e-12))),white,s==black);}
        case 23u: {return transfer_luma(transfer_saturation(paint,base),luma(b));}
        case 24u: {return transfer_luma(transfer_saturation(base,paint),luma(b));}
        case 25u: {return transfer_luma(s,luma(b));}
        case 26u: {return transfer_luma(b,luma(s));}
        default: {return s;}
    }
}

fn composite(dst:vec4u,src:vec4u,factor:u32,mode:u32,point:vec2u)->vec4u {
    if factor==0u || src.a==0u {return dst;}
    let amount=src.a*factor;
    if mode==1u {
        var bits=point.x*374761393u+point.y*668265263u+23281u;
        bits=(bits^(bits>>13u))*1274126177u;
        let noise=(bits^(bits>>16u)) & WORD;
        // Exact 48-bit threshold comparison on devices without u64:
        // floor(noise*65535²/65536) = noise*65534 for noise < 65536.
        return select(dst,vec4u(src.rgb,WORD),noise*65534u<amount);
    }
    if dst.a==0u {return vec4u(src.rgb,product(src.a,factor));}
    if mode==0u && factor==WORD && src.a==WORD {return src;}
    let bottom=vec4f(dst)/ONE;
    let top=vec3f(src.rgb)/ONE;
    let alpha=f32(amount)/(ONE*ONE);
    let keep=bottom.a*(1.0-alpha);
    let output_alpha=alpha+keep;
    var color=top;
    if mode!=0u {
        color=mix(top,intersection(mode,vec3f(dst.rgb),vec3f(src.rgb)),bottom.a);
    }
    return encode(vec4f((bottom.rgb*keep+color*alpha)/output_alpha,output_alpha));
}
