// Installed browser-side helper; never loaded into a page or handed to a worker.
// Sends only RGB24 320x240 / signed 16-bit mono 16 kHz samples over its pipe.
#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <fcntl.h>
#include <io.h>

#define TRY(expr) do { HRESULT hr_ = (expr); if (FAILED(hr_)) { \
    if (hr_ == E_ACCESSDENIED) { result = 4; } goto done; } } while (0)
#define RELEASE(type,obj) do { if (obj) type##_Release(obj); } while (0)
#include "media-samples.h"
static BYTE frame[CAPTURE_W*CAPTURE_H*3];

static DWORD WINAPI watch_parent(void *parent) {
    WaitForSingleObject((HANDLE)parent, INFINITE);
    ExitProcess(1); // Includes a blocked driver read after abrupt browser exit.
    return 0;
}

static int capture(int camera) {
    IMFAttributes *attr = NULL;
    IMFActivate **devices = NULL;
    IMFMediaSource *source = NULL;
    IMFSourceReader *reader = NULL;
    IMFMediaType *type = NULL, *native = NULL, *actual = NULL;
    UINT32 count = 0, width = 0, height = 0, rate = 0, channels = 0, bits = 0;
    LONG stride = 0;
    DWORD stream = camera ? MF_SOURCE_READER_FIRST_VIDEO_STREAM : MF_SOURCE_READER_FIRST_AUDIO_STREAM;
    unsigned phase = 0;
    ULONGLONG next_frame = 0;
    int result = 1;
    TRY(MFCreateAttributes(&attr, 2));
    TRY(IMFAttributes_SetGUID(attr, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        camera ? &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID : &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_GUID));
    TRY(MFEnumDeviceSources(attr, &devices, &count));
    if (!count) { result = 3; goto done; }
    TRY(IMFActivate_ActivateObject(devices[0], &IID_IMFMediaSource, (void **)&source));
    TRY(IMFAttributes_DeleteAllItems(attr));
    if (camera) TRY(IMFAttributes_SetUINT32(attr, &MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE));
    TRY(MFCreateSourceReaderFromMediaSource(source, attr, &reader));
    TRY(IMFSourceReader_SetStreamSelection(reader, MF_SOURCE_READER_ALL_STREAMS, FALSE));
    TRY(IMFSourceReader_SetStreamSelection(reader, stream, TRUE));
    TRY(MFCreateMediaType(&type));
    TRY(IMFMediaType_SetGUID(type, &MF_MT_MAJOR_TYPE, camera ? &MFMediaType_Video : &MFMediaType_Audio));
    TRY(IMFMediaType_SetGUID(type, &MF_MT_SUBTYPE, camera ? &MFVideoFormat_RGB32 : &MFAudioFormat_PCM));
    if (!camera) {
        TRY(IMFSourceReader_GetCurrentMediaType(reader, stream, &native));
        TRY(IMFMediaType_GetUINT32(native, &MF_MT_AUDIO_SAMPLES_PER_SECOND, &rate));
        TRY(IMFMediaType_GetUINT32(native, &MF_MT_AUDIO_NUM_CHANNELS, &channels));
        if (!rate || rate > 384000 || !channels || channels > 32) goto done;
        TRY(IMFMediaType_SetUINT32(type, &MF_MT_AUDIO_SAMPLES_PER_SECOND, rate));
        TRY(IMFMediaType_SetUINT32(type, &MF_MT_AUDIO_NUM_CHANNELS, channels));
        TRY(IMFMediaType_SetUINT32(type, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16));
        TRY(IMFMediaType_SetUINT32(type, &MF_MT_AUDIO_BLOCK_ALIGNMENT, channels*2));
        TRY(IMFMediaType_SetUINT32(type, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate*channels*2));
    }
    TRY(IMFSourceReader_SetCurrentMediaType(reader, stream, NULL, type));
    TRY(IMFSourceReader_GetCurrentMediaType(reader, stream, &actual));
    if (camera) {
        UINT64 size = 0;
        UINT32 stored_stride = 0;
        TRY(IMFMediaType_GetUINT64(actual, &MF_MT_FRAME_SIZE, &size));
        width = size >> 32; height = (UINT32)size;
        if (!width || !height || width > 16384 || height > 16384) goto done;
        if (SUCCEEDED(IMFMediaType_GetUINT32(actual, &MF_MT_DEFAULT_STRIDE, &stored_stride)))
            stride = (LONG)stored_stride;
        else TRY(MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.Data1, width, &stride));
        if (!stride || stride == LONG_MIN || labs(stride) < (LONG)width*4) goto done;
    } else {
        TRY(IMFMediaType_GetUINT32(actual, &MF_MT_AUDIO_BITS_PER_SAMPLE, &bits));
        if (bits != 16) goto done;
    }
    for (;;) {
        IMFSample *sample = NULL;
        IMFMediaBuffer *buf = NULL;
        BYTE *data = NULL;
        DWORD flags = 0, len = 0;
        int ok = 0;
        HRESULT hr = IMFSourceReader_ReadSample(reader, stream, 0, NULL, &flags, NULL, &sample);
        if (FAILED(hr) || (flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_ENDOFSTREAM |
                                    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED))) {
            RELEASE(IMFSample,sample); break;
        }
        if (!sample) continue;
        if (camera && GetTickCount64() < next_frame) { IMFSample_Release(sample); continue; }
        if (SUCCEEDED(IMFSample_ConvertToContiguousBuffer(sample, &buf)) &&
            SUCCEEDED(IMFMediaBuffer_Lock(buf, &data, NULL, &len))) {
            if (camera && hayate_frame(data, len, width, height, stride, frame)) {
                ok = fwrite(frame, 1, sizeof(frame), stdout) == sizeof(frame);
                next_frame = GetTickCount64() + 1000/CAPTURE_FPS;
            } else if (!camera) {
                ok = hayate_pcm(stdout, data, len, channels, rate, &phase);
            }
            IMFMediaBuffer_Unlock(buf);
        }
        RELEASE(IMFMediaBuffer,buf);
        IMFSample_Release(sample);
        if (!ok || fflush(stdout)) break;
    }
done:
    RELEASE(IMFMediaType,actual); RELEASE(IMFMediaType,native); RELEASE(IMFMediaType,type);
    RELEASE(IMFSourceReader,reader);
    if (source) { IMFMediaSource_Shutdown(source); IMFMediaSource_Release(source); }
    for (UINT32 i=0; i<count; i++) IMFActivate_Release(devices[i]);
    CoTaskMemFree(devices); RELEASE(IMFAttributes,attr);
    return result;
}

// Primary monitor only. Keep the desktop DC in the browser-owned helper;
// no screen-sized intermediate buffer crosses the pipe.
static int capture_display(void) {
    SetProcessDPIAware();
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    if (w <= 0 || h <= 0 || w > 32768 || h > 32768) return 3;
    HDC desktop = GetDC(NULL);
    if (!desktop) return 4;
    HDC out = CreateCompatibleDC(desktop);
    BITMAPINFO info = {0};
    info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth = CAPTURE_W;
    info.bmiHeader.biHeight = -CAPTURE_H;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    void *bits = NULL;
    HBITMAP bitmap = CreateDIBSection(desktop, &info, DIB_RGB_COLORS, &bits, NULL, 0);
    HGDIOBJ old = out && bitmap ? SelectObject(out, bitmap) : NULL;
    if (old && old != HGDI_ERROR && bits) {
        int dw = CAPTURE_W, dh = CAPTURE_H;
        if (w*dh > h*dw) dh = h*dw/w;
        else dw = w*dh/h;
        memset(bits, 0, CAPTURE_W*CAPTURE_H*4);
        SetStretchBltMode(out, HALFTONE);
        SetBrushOrgEx(out, 0, 0, NULL);
        while (GetSystemMetrics(SM_CXSCREEN)==w && GetSystemMetrics(SM_CYSCREEN)==h) {
            if (!StretchBlt(out, (CAPTURE_W-dw)/2, (CAPTURE_H-dh)/2, dw, dh,
                            desktop, 0, 0, w, h, SRCCOPY | CAPTUREBLT) || !GdiFlush()) break;
            if (!hayate_frame(bits, CAPTURE_W*CAPTURE_H*4, CAPTURE_W, CAPTURE_H,
                              CAPTURE_W*4, frame)) break;
            if (fwrite(frame, 1, sizeof(frame), stdout) != sizeof(frame) || fflush(stdout)) break;
            Sleep(1000/CAPTURE_FPS);
        }
        SelectObject(out, old);
    }
    if (bitmap) DeleteObject(bitmap);
    if (out) DeleteDC(out);
    ReleaseDC(NULL, desktop);
    return 1;
}

int main(int argc, char **argv) {
    if (argc != 3 || (strcmp(argv[1], "camera") && strcmp(argv[1], "microphone") && strcmp(argv[1], "display"))) return 2;
    char *end; DWORD pid = strtoul(argv[2], &end, 10);
    if (!pid || *end || GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) != FILE_TYPE_PIPE) return 2;
    HANDLE parent=OpenProcess(SYNCHRONIZE, FALSE, pid);
    if (!parent) return 1;
    HANDLE watcher = CreateThread(NULL, 0, watch_parent, parent, 0, NULL);
    if (!watcher) return 1;
    CloseHandle(watcher);
    if (_setmode(_fileno(stdout), _O_BINARY) == -1) return 1;
    if (!strcmp(argv[1], "display")) return capture_display();
    if (FAILED(CoInitializeEx(NULL, COINIT_MULTITHREADED))) return 1;
    if (FAILED(MFStartup(MF_VERSION, MFSTARTUP_FULL))) { CoUninitialize(); return 1; }
    int status = capture(!strcmp(argv[1], "camera"));
    MFShutdown(); CoUninitialize(); return status;
}
