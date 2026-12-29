// Build a single-threaded AOT schedule on the runner. No Halide compiler,
// runtime initialization, or JIT work contributes to the measurements.
#include <Halide.h>
using namespace Halide;
int main(){
    ImageParam src(UInt(16),2,"source");
    Param<int32_t> sharp("sharp");
    Var x("x"),y("y");
    Func edge=BoundaryConditions::repeat_edge(src), row("row"), output("result");
    auto kernel=[](Expr a,Expr b,Expr c,Expr d,Expr e){
        return cast<int32_t>(a)+4*(cast<int32_t>(b)+cast<int32_t>(d))+6*cast<int32_t>(c)+cast<int32_t>(e);
    };
    row(x,y)=kernel(edge(x-2,y),edge(x-1,y),edge(x,y),edge(x+1,y),edge(x+2,y));
    Expr blur=(kernel(row(x,y-2),row(x,y-1),row(x,y),row(x,y+1),row(x,y+2))+128)>>8;
    Expr enhanced=clamp(2*cast<int32_t>(src(x,y))-blur,0,65535);
    output(x,y)=cast<uint16_t>(select(sharp!=0,enhanced,blur));
    Target cpu=get_host_target();
    int lanes=cpu.natural_vector_size<int32_t>();
    output.vectorize(x,lanes,TailStrategy::GuardWithIf);
    row.store_root().compute_at(output,y).fold_storage(y,8).vectorize(x,lanes,TailStrategy::GuardWithIf);
    output.compile_to_static_library("halide_filter",{src,sharp},"halide_filter",cpu);
}
