// Fixed output format consumed by browser::permissions. Input buffers may
// have row padding and either orientation; never read outside a locked sample.
#ifndef KAZE_MEDIA_SAMPLES_H
#define KAZE_MEDIA_SAMPLES_H
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define CAPTURE_W 320
#define CAPTURE_H 240
#define CAPTURE_FPS 8
#define CAPTURE_RATE 16000

static int hayate_frame(const uint8_t *input, size_t length, unsigned width, unsigned height,
                      int32_t stride, uint8_t rgb[CAPTURE_H*CAPTURE_W*3]) {
    if (!width || !height || width > 16384 || height > 16384) return 0;
    uint64_t pitch = stride < 0 ? (uint64_t)(-(int64_t)stride) : (uint64_t)stride;
    if (pitch < width*4 || pitch*(height-1) + width*4 > length) return 0;
    for (unsigned y=0; y<CAPTURE_H; y++) {
        unsigned row = y*height/CAPTURE_H;
        if (stride < 0) row = height-1-row;
        const uint8_t *p = input + row*pitch;
        for (unsigned x=0; x<CAPTURE_W; x++) {
            const uint8_t *bgra = p + (x*width/CAPTURE_W)*4;
            uint8_t *dst = rgb + (y*CAPTURE_W+x)*3;
            dst[0]=bgra[2]; dst[1]=bgra[1]; dst[2]=bgra[0];
        }
    }
    return 1;
}

static int hayate_pcm(FILE *sink, const uint8_t *input, size_t length,
                    unsigned channels, unsigned rate, unsigned *phase) {
    if (!channels || channels>32 || !rate || rate>384000 || length%(channels*2)) return 0;
    for (size_t i=0; i<length; i+=channels*2) {
        int sum=0;
        for (unsigned c=0; c<channels; c++) {
            const uint8_t *s = input+i+2*c;
            int u = s[0] | (s[1]<<8);
            sum += u >= 32768 ? u-65536 : u;
        }
        uint16_t mono = (uint16_t)(sum/(int)channels);
        uint8_t le[2] = {(uint8_t)mono, (uint8_t)(mono>>8)};
        for (*phase+=CAPTURE_RATE; *phase>=rate; *phase-=rate)
            if (fwrite(le, sizeof(le), 1, sink) != 1) return 0;
    }
    return 1;
}
#endif
