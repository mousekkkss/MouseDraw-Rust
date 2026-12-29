// Laboratory only. Batch C ABI on unsigned interleaved pixels. The Clang
// vectors are widened to u32 before multiplication, with no float conversions.
#include <cstdint>
#include <cstring>
#include <algorithm>
using H=uint16_t;
using U=uint32_t;
#if defined(__AVX2__)
constexpr int N=8;
#else
constexpr int N=4;
#endif
using Words=H __attribute__((ext_vector_type(N)));
using Wide=U __attribute__((ext_vector_type(N)));
static inline Wide read16(const H *src) {
    Words x;
    std::memcpy(&x,src,sizeof(x));
    return __builtin_convertvector(x,Wide);
}
static inline void put16(H *dst,Wide x) {
    Words v=__builtin_convertvector(x,Words);
    std::memcpy(dst,&v,sizeof(v));
}
static inline Wide norm(Wide v) {
    Wide z=v+32768u;
    return (z+(z>>16))>>16;
}
extern "C" void cpp_paper(H *rgba,const H *color,int pixels) {
    Wide bg{},opaque{};
    for(int c=0;c<N;c++){
        bg[c]=c%4==3?0:color[c%4];
        opaque[c]=c%4==3?65535:0;
    }
    int i=0;
    for(;i+N/4<=pixels;i+=N/4){
        auto v=read16(rgba+4*i);
        Wide alpha{};
        for(int c=0;c<N;++c) alpha[c]=v[c|3];
        put16(rgba+4*i,norm(v*alpha+bg*(65535u-alpha))|opaque);
    }
    for(;i<pixels;i++){
        auto p=rgba+4*i;
        U a=p[3];
        for(int c=0;c<3;c++) p[c]=(p[c]*a+color[c]*(65535u-a)+32767u)/65535u;
        p[3]=65535;
    }
}
extern "C" void cpp_mask(const H *__restrict a,const H *__restrict b,
                         H *__restrict out,int n) {
    int i=0;
    for(;i+N<=n;i+=N) put16(out+i,norm(read16(a+i)*read16(b+i)));
    for(;i<n;i++) out[i]=(U(a[i])*b[i]+32767u)/65535u;
}

static inline U combine(U a,U b,U c,U d,U e) {return a+4u*(b+d)+6u*c+e;}

// A16, clamped border. Five intermediate scanlines, no full-sized scratch
// image. Round only once after both passes.
extern "C" void cpp_filter(const H *__restrict src,H *__restrict out,U *__restrict tmp,
                           int w,int h,int sharpen) {
    for(int i=0;i<h+4;i++){
        auto row=src+w*std::clamp(i-2,0,h-1);
        auto dst=tmp+w*(i%5);
        auto edge=[&](int x){
            auto get=[&](int q){return row[std::clamp(q,0,w-1)];};
            dst[x]=combine(get(x-2),get(x-1),get(x),get(x+1),get(x+2));
        };
        int x=0;
        for(;x<std::min(w,2);x++) edge(x);
        for(;x+2<w;x++) dst[x]=combine(row[x-2],row[x-1],row[x],row[x+1],row[x+2]);
        for(;x<w;x++) edge(x);
        if(i<4) continue;
        auto a=tmp+w*((i-4)%5), b=tmp+w*((i-3)%5), c=tmp+w*((i-2)%5), d=tmp+w*((i-1)%5);
        auto line=out+w*(i-4);
        auto original=src+w*(i-4);
        for(int q=0;q<w;q++){
            int blur=(combine(a[q],b[q],c[q],d[q],dst[q])+128)>>8;
            line[q]=sharpen?std::clamp(2*original[q]-blur,0,65535):blur;
        }
    }
}
extern "C" void cpp_over(H *__restrict below,const H *__restrict above,int pixels) {
    Wide opaque{};
    for(int c=3;c<N;c+=4) opaque[c]=65535;
    int i=0;
    for(;i+N/4<=pixels;i+=N/4){
        auto v=read16(above+4*i);
        Wide alpha{};
        for(int c=0;c<N;++c) alpha[c]=v[c|3];
        auto bg=read16(below+4*i);
        put16(below+4*i,norm(v*alpha+bg*(65535u-alpha))|opaque);
    }
    for(;i<pixels;i++){
        auto p=above+4*i;
        H* d=below+4*i;
        U a=p[3];
        for(int c=0;c<3;c++) d[c]=(p[c]*a+d[c]*(65535u-a)+32767u)/65535u;
    }
}
