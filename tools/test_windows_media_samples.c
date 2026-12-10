// cc -Wall -Wextra -Werror tools/test_windows_media_samples.c -o /tmp/media-test && /tmp/media-test
#include "../packaging/media-samples.h"
#include <assert.h>
int main(void) {
    static uint8_t rgb[CAPTURE_W*CAPTURE_H*3];
    // Two one-pixel rows; first red, second blue. Eight-byte input row pitch.
    const uint8_t rows[] = {0,0,255,0,19,19,19,19,255,0,0,0};
    assert(hayate_frame(rows,sizeof(rows),1,2,8,rgb));
    assert(rgb[0]==255 && rgb[1]==0 && rgb[2]==0);
    assert(hayate_frame(rows,sizeof(rows),1,2,-8,rgb));
    assert(rgb[0]==0 && rgb[2]==255 && rgb[sizeof(rgb)-3]==255);
    assert(!hayate_frame(rows,sizeof(rows)-1,1,2,8,rgb));
    assert(!hayate_frame(rows,sizeof(rows),1,2,3,rgb));
    const uint8_t stereo[] = {0,1,0,3, 0,255,0,253}; // +/-512 after mixing
    FILE *f = tmpfile(); assert(f);
    unsigned phase = 0;
    assert(hayate_pcm(f,stereo,sizeof(stereo),2,8000,&phase));
    rewind(f); uint8_t actual[8];
    assert(fread(actual,1,8,f)==8);
    const uint8_t expected[] = {0,2,0,2,0,254,0,254};
    assert(!memcmp(actual,expected,sizeof(expected)));
    assert(!hayate_pcm(f,stereo,3,2,48000,&phase));
    fclose(f);
    f=tmpfile(); assert(f); phase=0;
    for (int i=0;i<6;i++) assert(hayate_pcm(f,stereo,4,2,48000,&phase));
    assert(ftell(f)==4 && phase==0);
    fclose(f); return 0;
}
