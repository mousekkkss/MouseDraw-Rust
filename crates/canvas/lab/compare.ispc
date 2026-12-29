// Single-threaded SPMD versions. Each export processes the full span or
// rectangle, including masked tails. The caller owns all buffers.
static inline uint32 normalized(uint32 v){
    uint32 z=v+32768u;
    return (z+(z>>16))>>16;
}
export void spmd_paper(uniform uint16 rgba[],uniform uint16 color[],uniform int count){
    foreach(i=0 ... count){
        uint32 alpha=rgba[4*i+3];
        for(uniform int c=0;c<3;c++){
            uint32 fg=rgba[4*i+c];
            uint32 bg=color[c];
            rgba[4*i+c]=(uint16)normalized(fg*alpha+bg*(65535u-alpha));
        }
        rgba[4*i+3]=65535;
    }
}
export void spmd_mask(uniform uint16 a[],uniform uint16 b[],uniform uint16 out[],uniform int n){
    foreach(i=0 ... n) out[i]=(uint16)normalized((uint32)a[i]*(uint32)b[i]);
}
static inline uint32 kernel(uint32 a,uint32 b,uint32 c,uint32 d,uint32 e){
    return a+4u*(b+d)+6u*c+e;
}
export void spmd_filter(uniform uint16 src[],uniform uint16 out[],uniform uint32 tmp[],
                        uniform int width, uniform int height, uniform int sharpen){
    for(uniform int i=0;i<height+4;i++){
        uniform int row=width*clamp(i-2,0,height-1);
        uniform int base=width*(i%5);
        if (width>=5) {
            foreach(x=2 ... width-2) {
                int p=row+x;
                tmp[base+x]=kernel(src[p-2],src[p-1],src[p],src[p+1],src[p+2]);
            }
        }
        for(uniform int e=0;e<min(width,4);e++){
            uniform int x=e<2?e:width+1-e;
            tmp[base+x]=(uniform uint32)src[row+max(0,x-2)]+src[row+min(width-1,x+2)]
                +4u*((uniform uint32)src[row+max(0,x-1)]+src[row+min(width-1,x+1)])
                +6u*src[row+x];
        }
        if(i>=4){
            uniform int a=width*((i-4)%5), b=width*((i-3)%5);
            uniform int c=width*((i-2)%5), d=width*((i-1)%5);
            uniform int dst=width*(i-4);
            foreach(x=0 ... width){
                int blur=(int)((kernel(tmp[a+x],tmp[b+x],tmp[c+x],tmp[d+x],tmp[base+x])+128u)>>8);
                out[dst+x]=(uint16)(sharpen!=0?clamp(2*(int)src[dst+x]-blur,0,65535):blur);
            }
        }
    }
}
export void spmd_over(uniform uint16 below[],uniform uint16 above[],uniform int count){
    foreach(i=0 ... count){
        uint32 a=above[4*i+3];
        for(uniform int c=0;c<3;c++){
            uint32 fg=above[4*i+c];
            uint32 bg=below[4*i+c];
            below[4*i+c]=(uint16)normalized(fg*a+bg*(65535u-a));
        }
    }
}
