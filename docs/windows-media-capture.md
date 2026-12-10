# Windows camera and microphone capture

The installer includes a Media Foundation helper beside the browser EXE. No
FFmpeg installation is required. On Windows N, install the official Media
Feature Pack if the operating-system libraries are absent.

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
3. Allow microphone separately, record a short test phrase with Kaze's WAV
   MediaRecorder path and play it locally. Check that the signal is not silent,
   distorted or at the wrong speed.
4. Request both, then revoke camera permission, navigate away and close the tab
   in separate runs. Check that no stale helper or active device remains.
5. Disable a device or desktop-app access in Windows Privacy settings. A fresh
   request must fail, never returning a silent or synthetic “live” stream.

The C conversion unit test is hardware-independent:
`cc -Wall -Wextra -Werror tools/test_windows_media_samples.c -o /tmp/kaze-media-samples && /tmp/kaze-media-samples`.
A cross-build or a no-device Wine smoke test does not verify a Windows device.
