// Browser-side fixed-format Windows Media Foundation H.264 pipe bridge.
// Never grant this executable network access or directly pass it a page handle.
// The decoder must run inside the browser's restricted media process boundary.
#define COBJMACROS
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mftransform.h>
#include <mferror.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <fcntl.h>
#include <io.h>
#include <string.h>
static HRESULT configure(IMFTransform *t,int encoder) {
    IMFMediaType *raw=NULL,*h=NULL; HRESULT hr;
#define GO(x) if (FAILED(hr=(x))) goto end
    GO(MFCreateMediaType(&raw)); GO(MFCreateMediaType(&h));
    IMFMediaType *types[2]={h,raw};
    for(int i=0;i<2;i++) {
        GO(IMFMediaType_SetGUID(types[i],&MF_MT_MAJOR_TYPE,&MFMediaType_Video));
        GO(IMFMediaType_SetGUID(types[i],&MF_MT_SUBTYPE,i?&MFVideoFormat_NV12:&MFVideoFormat_H264));
        GO(IMFMediaType_SetUINT64(types[i],&MF_MT_FRAME_SIZE,((UINT64)320<<32)|240));
        GO(IMFMediaType_SetUINT64(types[i],&MF_MT_FRAME_RATE,((UINT64)8<<32)|1));
        GO(IMFMediaType_SetUINT64(types[i],&MF_MT_PIXEL_ASPECT_RATIO,((UINT64)1<<32)|1));
        GO(IMFMediaType_SetUINT32(types[i],&MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive));
    }
    GO(IMFMediaType_SetUINT32(h,&MF_MT_AVG_BITRATE,300000));
    if(encoder) GO(IMFMediaType_SetUINT32(h,&MF_MT_MPEG2_PROFILE,66)); // H.264 baseline; no B slices
    IMFAttributes *attrs=NULL;
    if(SUCCEEDED(IMFTransform_GetAttributes(t,&attrs))) { IMFAttributes_SetUINT32(attrs,&MF_LOW_LATENCY,TRUE); IMFAttributes_Release(attrs); }
    if(encoder) { GO(IMFTransform_SetOutputType(t,0,h,0)); GO(IMFTransform_SetInputType(t,0,raw,0)); }
    else { GO(IMFTransform_SetInputType(t,0,h,0)); GO(IMFTransform_SetOutputType(t,0,raw,0)); }
end:
    if(raw) IMFMediaType_Release(raw);
    if(h) IMFMediaType_Release(h);
    return hr;
}

static IMFTransform *make_transform(int enc) {
    MFT_REGISTER_TYPE_INFO h={MFMediaType_Video,MFVideoFormat_H264};
    IMFActivate **list=NULL; UINT32 n=0;IMFTransform *chosen=NULL;
    HRESULT hr=MFTEnumEx(enc?MFT_CATEGORY_VIDEO_ENCODER:MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_SYNCMFT|MFT_ENUM_FLAG_LOCALMFT|MFT_ENUM_FLAG_SORTANDFILTER,
            enc?NULL:&h,enc?&h:NULL,&list,&n);
    if(FAILED(hr)) return NULL;
    for(UINT32 i=0;i<n;i++) {
        IMFTransform *t=NULL;
        if(!chosen && SUCCEEDED(IMFActivate_ActivateObject(list[i],&IID_IMFTransform,(void**)&t))) {
            if(SUCCEEDED(configure(t,enc))) chosen=t; else IMFTransform_Release(t);
        }
        IMFActivate_Release(list[i]);
    }
    CoTaskMemFree(list);
    if(chosen) {
        IMFTransform_ProcessMessage(chosen,MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,0);
        IMFTransform_ProcessMessage(chosen,MFT_MESSAGE_NOTIFY_START_OF_STREAM,0);
    }
    return chosen;
}
static IMFSample *alloc_sample(DWORD size) {
    IMFSample *s=NULL; IMFMediaBuffer *b=NULL;
    if(FAILED(MFCreateSample(&s)) || FAILED(MFCreateMemoryBuffer(size,&b)) ||
       FAILED(IMFSample_AddBuffer(s,b))) { if(s) IMFSample_Release(s);s=NULL; }
    if(b) IMFMediaBuffer_Release(b);
    return s;
}
#define WIDTH 320u
#define HEIGHT 240u
#define PIXELS (WIDTH*HEIGHT)
#define RGB_SIZE (3*PIXELS)
#define YUV_SIZE (3*PIXELS/2)
#define MAX_AU (512*1024u)
static BYTE input[MAX_AU],converted[RGB_SIZE];
static BYTE clip(int v) { return v<0?0:v>255?255:(BYTE)v; }

// BT.601 limited-range NV12. Chroma samples average a 2x2 RGB block.
static void to_nv12(const BYTE *rgb, BYTE *yuv) {
    for(unsigned y=0;y<HEIGHT;y+=2) for(unsigned x=0;x<WIDTH;x+=2) {
        int r4=0,g4=0,b4=0;
        for(unsigned j=0;j<2;j++) for(unsigned k=0;k<2;k++){
            unsigned i=(y+j)*WIDTH+x+k;
            int r=rgb[3*i],g=rgb[3*i+1],b=rgb[3*i+2];
            yuv[i]=clip(((66*r+129*g+25*b+128)>>8)+16);
            r4+=r;g4+=g;b4+=b;
        }
        unsigned uv=PIXELS+y/2*WIDTH+x;
        yuv[uv]=clip(((-38*r4-74*g4+112*b4+512)>>10)+128);
        yuv[uv+1]=clip(((112*r4-94*g4-18*b4+512)>>10)+128);
    }
}
static void to_rgb(const BYTE *yuv, BYTE *rgb) {
    for(unsigned y=0;y<HEIGHT;y++) for(unsigned x=0;x<WIDTH;x++){
        unsigned i=y*WIDTH+x,uv=PIXELS+y/2*WIDTH+(x&~1u);
        int c=(int)yuv[i]-16,d=(int)yuv[uv]-128,e=(int)yuv[uv+1]-128;
        rgb[3*i]=clip((298*c+409*e+128)>>8);
        rgb[3*i+1]=clip((298*c-100*d-208*e+128)>>8);
        rgb[3*i+2]=clip((298*c+516*d+128)>>8);
    }
}
static int annex_b(const BYTE *p,DWORD n) {
    return (n>=4 && !p[0] && !p[1] && p[2]==1) ||
           (n>=5 && !p[0] && !p[1] && !p[2] && p[3]==1);
}
static LONGLONG first_input=-1, first_output=-1;
static uint64_t output_count;
static int write_record(const BYTE *p,DWORD n,LONGLONG ts) {
    if(first_input<0) return 0;
    if(first_output<0) first_output=ts;
    // Some Windows-compatible MFTs use a different presentation clock base.
    // Reordered later presentation timestamps retain their relative offsets.
    if(ts<first_output || ts-first_output>INT64_MAX-first_input) return 0;
    ts=first_input+(ts-first_output);
    // Windows x64 is little-endian. Write fields separately: no ABI padding.
    output_count++;
    return fwrite(&n,4,1,stdout)==1 && fwrite(&ts,8,1,stdout)==1 &&
           fwrite(p,1,n,stdout)==n && !fflush(stdout);
}
static int expected_nv12(IMFMediaType *mt) {
    GUID sub; UINT64 size; UINT32 stride=WIDTH;
    HRESULT shr=IMFMediaType_GetUINT32(mt,&MF_MT_DEFAULT_STRIDE,&stride);
    return (FAILED(shr)||stride==WIDTH) &&
           SUCCEEDED(IMFMediaType_GetGUID(mt,&MF_MT_SUBTYPE,&sub)) &&
           IsEqualGUID(&sub,&MFVideoFormat_NV12) &&
           SUCCEEDED(IMFMediaType_GetUINT64(mt,&MF_MT_FRAME_SIZE,&size)) &&
           size==(((UINT64)WIDTH<<32)|HEIGHT);
}
static HRESULT reset_output(IMFTransform *t) {
    // Accept only tightly packed, fixed-size NV12; never silently reinterpret
    // a new resolution, stride or subtype as the previous allocation.
    for(unsigned i=0;i<64;i++){
        IMFMediaType *mt=NULL;
        HRESULT hr=IMFTransform_GetOutputAvailableType(t,0,i,&mt);
        if(FAILED(hr)) return hr;
        if(expected_nv12(mt)) hr=IMFTransform_SetOutputType(t,0,mt,0);
        else hr=MF_E_INVALIDMEDIATYPE;
        IMFMediaType_Release(mt);
        if(SUCCEEDED(hr)) return S_OK;
    }
    return MF_E_INVALIDMEDIATYPE;
}
static HRESULT pull(IMFTransform *t,int enc) {
    for(unsigned guard=0;guard<64;guard++) {
        MFT_OUTPUT_STREAM_INFO info={0};
        HRESULT hr=IMFTransform_GetOutputStreamInfo(t,0,&info);
        if(FAILED(hr)) return hr;
        MFT_OUTPUT_DATA_BUFFER out={0}; DWORD status=0;
        if(!(info.dwFlags&MFT_OUTPUT_STREAM_PROVIDES_SAMPLES)) {
            if(info.cbSize>4*1024*1024u) return MF_E_INVALIDMEDIATYPE;
            out.pSample=alloc_sample(info.cbSize?info.cbSize:(enc?MAX_AU:YUV_SIZE));
            if(!out.pSample) return E_OUTOFMEMORY;
        }
        hr=IMFTransform_ProcessOutput(t,0,1,&out,&status);
        if(out.pEvents) IMFCollection_Release(out.pEvents);
        if(hr==MF_E_TRANSFORM_STREAM_CHANGE && !enc) {
            if(out.pSample) IMFSample_Release(out.pSample);
            hr=reset_output(t); if(FAILED(hr)) return hr;
            continue;
        }
        if(FAILED(hr)){
            if(out.pSample) IMFSample_Release(out.pSample);
            return hr==MF_E_TRANSFORM_NEED_MORE_INPUT?S_OK:hr;
        }
        if(!out.pSample) return E_FAIL;
        IMFMediaBuffer *b=NULL; LONGLONG ts=0; BYTE *p=NULL;DWORD n=0;
        hr=IMFSample_GetSampleTime(out.pSample,&ts);
        if(SUCCEEDED(hr)) hr=IMFSample_ConvertToContiguousBuffer(out.pSample,&b);
        if(SUCCEEDED(hr)) hr=IMFMediaBuffer_Lock(b,&p,NULL,&n);
        if(SUCCEEDED(hr)) {
            int ok=0;
            if(enc && n<=MAX_AU && annex_b(p,n)) ok=write_record(p,n,ts);
            if(!enc && n==YUV_SIZE) { to_rgb(p,converted);ok=write_record(converted,RGB_SIZE,ts); }
            IMFMediaBuffer_Unlock(b); if(!ok) hr=E_FAIL;
        }
        if(b) IMFMediaBuffer_Release(b);
        IMFSample_Release(out.pSample);
        if(FAILED(hr)) return hr;
    }
    return E_FAIL;
}
static HRESULT submit(IMFTransform *t,int enc,DWORD n,LONGLONG ts) {
    if(first_input<0) first_input=ts;
    const BYTE *bytes=input;
    if(enc) { to_nv12(input,converted);bytes=converted;n=YUV_SIZE; }
    IMFSample *s=alloc_sample(n); if(!s) return E_OUTOFMEMORY;
    IMFMediaBuffer *b=NULL; BYTE *dst=NULL;
    HRESULT hr=IMFSample_GetBufferByIndex(s,0,&b);
    if(SUCCEEDED(hr)) hr=IMFMediaBuffer_Lock(b,&dst,NULL,NULL);
    if(SUCCEEDED(hr)) {
        memcpy(dst,bytes,n); IMFMediaBuffer_Unlock(b);
        hr=IMFMediaBuffer_SetCurrentLength(b,n);
    }
    if(b) IMFMediaBuffer_Release(b);
    if(SUCCEEDED(hr)) hr=IMFSample_SetSampleTime(s,ts);
    if(SUCCEEDED(hr)) hr=IMFSample_SetSampleDuration(s,1250000);
    if(SUCCEEDED(hr)) hr=IMFTransform_ProcessInput(t,0,s,0);
    IMFSample_Release(s);
    if(SUCCEEDED(hr)) hr=pull(t,enc);
    return hr;
}
// A production build will not process even one frame outside an AppContainer
// job. The synthetic Wine test builds a separate, non-shipping test executable.
#ifndef KAZE_SYNTHETIC_CODEC_TEST
static int confined(void) {
    HANDLE token=NULL; BOOL in_job=FALSE; DWORD app=0,size=0;
    if(!IsProcessInJob(GetCurrentProcess(),NULL,&in_job)||!in_job||
       !OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token)) return 0;
    BOOL ok=GetTokenInformation(token,TokenIsAppContainer,&app,sizeof(app),&size);
    CloseHandle(token); return ok && app;
}
#endif
int main(int argc,char **argv) {
    if(argc!=2 || (strcmp(argv[1],"encode") && strcmp(argv[1],"decode")) ||
       GetFileType(GetStdHandle(STD_INPUT_HANDLE))!=FILE_TYPE_PIPE ||
       GetFileType(GetStdHandle(STD_OUTPUT_HANDLE))!=FILE_TYPE_PIPE) return 2;
#ifndef KAZE_SYNTHETIC_CODEC_TEST
    if(!confined()) return 5;
#endif
    if(_setmode(_fileno(stdin),_O_BINARY)==-1 || _setmode(_fileno(stdout),_O_BINARY)==-1) return 1;
    if(FAILED(CoInitializeEx(NULL,COINIT_MULTITHREADED))) return 1;
    if(FAILED(MFStartup(MF_VERSION,MFSTARTUP_FULL))) { CoUninitialize();return 1; }
    int enc=!strcmp(argv[1],"encode"); IMFTransform *t=make_transform(enc);
    int rc=1;
    if(t && fwrite("KMC1",1,4,stdout)==4 && !fflush(stdout)) {
        for(;;) {
            DWORD n=0; LONGLONG ts=0; size_t nr=fread(&n,1,4,stdin);
            if(!nr && feof(stdin)) {
                if(SUCCEEDED(IMFTransform_ProcessMessage(t,MFT_MESSAGE_COMMAND_DRAIN,0)) &&
                   SUCCEEDED(pull(t,enc))) rc=0;
                break;
            }
            if(nr!=4 || (enc?n!=RGB_SIZE:!n || n>MAX_AU) ||
               fread(&ts,1,8,stdin)!=8 || ts<0 || fread(input,1,n,stdin)!=n ||
               (!enc && !annex_b(input,n))) {rc=2;break;}
            uint64_t before=output_count;
            if(FAILED(submit(t,enc,n,ts))) break;
            if(enc && output_count==before) {
                // Some MFTs ignore low-latency hints and retain several seconds
                // of input. Never send stale camera frames as a live stream:
                // drain the current picture then start a fresh coding sequence.
                if(FAILED(IMFTransform_ProcessMessage(t,MFT_MESSAGE_COMMAND_DRAIN,0)) ||
                   FAILED(pull(t,1)) || output_count==before) break;
                IMFTransform_Release(t); t=make_transform(1);
                if(!t) break;
                first_input=-1; first_output=-1;
            }
        }
        if(t) IMFTransform_Release(t);
    }
    MFShutdown();CoUninitialize();return rc;
}
