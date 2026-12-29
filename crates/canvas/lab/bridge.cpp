#include <HalideBuffer.h>
#include "halide_filter.h"
extern "C" int run_halide(const uint16_t *src,uint16_t *out,int w,int h,int sharp) {
    Halide::Runtime::Buffer<const uint16_t> input(src,w,h);
    Halide::Runtime::Buffer<uint16_t> output(out,w,h);
    return halide_filter(input.raw_buffer(),sharp,output.raw_buffer());
}
