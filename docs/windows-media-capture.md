# Windows camera, microphone and display capture

For the user-facing capture and calling guide, see [Media and WebRTC](webrtc.md) / [日本語](../docs-ja/webrtc.md). The local capture path below does not, on its own, establish a remote call.

The installer includes a Media Foundation helper beside the browser EXE. No
FFmpeg installation is required. On Windows N, install the official Media
Feature Pack if the operating-system libraries are absent.

The development build also uses the helper for display sharing. The browser asks for consent to share the primary monitor on each request. The helper scales the primary display to 320 × 240 with GDI, sends RGB frames at up to 8 fps and captures no system audio. The display module and stop control are independent of the camera and microphone.

The browser obtains permission for the requesting document before starting a
helper for each requested input. It selects the first enumerated device of that
type; there is no device picker. A site receives a track only after samples
arrive. The capture indicator can stop capture, and changing the site permission
or closing the owning tab ends it. Windows privacy settings for desktop apps
still apply. No samples are written to disk by the helper.

The delivered local data is 320×240 RGB at up to 8 frames/s and mono 16 kHz
signed PCM. This is local capture, **not** a remote WebRTC media transport or
an assertion of support for ICE, DTLS, SRTP, or calling services.

## Checking on a Windows machine

Use an installed build and a trusted HTTPS test page you control. Use a
non-sensitive camera scene; do not send or upload the captured media.

1. Request video and deny permission: no preview and no live capture indicator.
2. Allow video, then confirm real motion, image orientation and colors. Stop
   the track; the indicator and camera light should turn off.
3. Allow microphone separately, record a short test phrase with Hayate's WAV
   MediaRecorder path and play it locally. Check that the signal is not silent,
   distorted or at the wrong speed.
4. Request both, then revoke camera permission, navigate away and close the tab
   in separate runs. Check that no stale helper or active device remains.
5. Disable a device or desktop-app access in Windows Privacy settings. A fresh
   request must fail, never returning a silent or synthetic “live” stream.

The C conversion unit test is hardware-independent:
`cc -Wall -Wextra -Werror tools/test_windows_media_samples.c -o /tmp/hayate-media-samples && /tmp/hayate-media-samples`.
A cross-build or a no-device Wine smoke test does not verify a Windows device.

## Fixed-format Windows H.264 codec bridge

Separately from capture, the signed-in browser can start one H.264 transform per
direction using `sandbox::WindowsCodec::start(WindowsCodecMode::{Encode,Decode})`.
Start on a background thread. It can take five seconds or fail if the installed
OS lacks a synchronous Media Foundation H.264 MFT or disallows it in a restricted
worker. No unrestricted fallback exists. The worker opens no devices or sockets.

The installed helper is `bin/hayate-media-codec.exe encode|decode`. Production
refuses direct launch outside an AppContainer job. The parent creates a dedicated
zero-capability AppContainer, assigns a kill-on-close job, verifies the SID/job
before resuming the process, and inherits only the three stdio handles. The
codec-only job permits one process, caps memory at 256 MiB and CPU at 15%, and
has a two-hour wall-clock limit. Existing CSS/page sandbox limits are unchanged.
Drop the instance at track removal, document invalidation or permission revocation.

After Media Foundation negotiation the helper writes four bytes `KMC1` to stdout.
Both pipes then carry `u32le size, i64le presentation timestamp (100 ns), size bytes`.
Encode input/decode output is 320×240 RGB24; compressed data is one Annex-B H.264
access unit (max 512 KiB), not RTP. The helper requests baseline at 8 fps. MFTs
that retain encoder input are drained and restarted rather than delivering stale
camera frames; this may increase bandwidth. Do not advertise a negotiated H.264
profile without checking the actual emitted SPS. Treat corrupt, unsupported or
changed formats as track errors. Calls to `try_write` and `try_read` are bounded
and nonblocking after startup. The caller must packetize/depacketize RTP, handle
backpressure, authorization, shutdown, and ensure a compatible remote codec.

For a hardware-independent developer test, compile `packaging/media-codec.c` with
the installer's flags plus `-DKAZE_SYNTHETIC_CODEC_TEST` **only for the test
binary**. Run `python tools/test_windows_media_codec.py [--wine wine] TEST.exe`.
A separate check with the production build and `--production-refuses-unconfined`
must reject direct execution. Windows job parameters have a target-specific Rust
test, `installed_codec_job_enforces_limits`. Passing synthetic Wine tests does not
establish actual AppContainer MFT activation or interoperability with another browser
on Windows; both must be checked on a supported Windows installation.
