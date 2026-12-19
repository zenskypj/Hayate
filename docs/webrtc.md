# Media capture and experimental WebRTC

Capture and a remote call are separate. A trusted HTTPS page can ask for local camera or microphone permission without enabling WebRTC. A camera can preview in `video.srcObject`; the microphone recording path produces WAV. A local preview or recording does not demonstrate a remote call. The address-bar permission panel shows the origin; the browser's capture indicator can stop active capture. Don't enable an input you don't intend to use.

The development build adds an independent screen sharing module. It defaults to off. On local X11 it needs FFmpeg with x11grab. On Windows it uses the bundled capture helper for the primary monitor. The browser asks for the target monitor on every request. Screen sharing includes everything visible there, including notifications. Output is video only at 320 × 240 and up to 8 fps. Switching tabs or turning off sharing ends the track. The [local preview fixture](../tests/fixtures/display-capture.html) can run on a loopback HTTP server.

| Mode | What you can test | Prerequisite |
| --- | --- | --- |
| Local capture | Preview and a short recording on a test page you control | Supported Linux or Windows capture stack, OS access and a site grant |
| Same-computer WebRTC | A fixture on the opted-in origin; SCTP data channels and local media paths | Exact numeric loopback origin; same browser profile |
| Managed WebRTC | Remote mono PCMU audio and H.264 Baseline video | An approved HTTPS origin and one configured TURN relay, used by both endpoints |

## Try loopback without opening a device

Set `KAZE_RTC_LOOPBACK_ORIGIN=http://127.0.0.1:8787` in the environment launching Hayate if your test server uses that exact HTTP origin. Supply its actual port; `localhost` is not the numeric origin in this example. Turn the setting off and restart to return to normal. Browser defaults do not expose the experimental peer interface. To run the existing synthetic data-channel test on Linux after building:

```sh
python3 tools/test_rtc_desktop_loopback.py target/debug/hayate --cross-tab
python3 tools/test_rtc_desktop_loopback.py target/debug/hayate --disabled
```

The first opens two independent tabs and checks data exchange. The second checks that the interface is absent without enabling the test origin; neither opens your real microphone or camera.

## Configure an approved TURN deployment

Set `KAZE_RTC_MANAGED_CONFIG` to an absolute path to a local JSON file on each browser host. Keep the file out of the page profile, repository, shared folders and logs. Restrict access (0600 on Linux; private ACL on Windows). The fields are:

| Key | Meaning |
| --- | --- |
| `site` | Exact canonical HTTPS origin, no trailing path or slash |
| `listener` | One numeric public IPv4 address and UDP port of the TURN listener |
| `first_port`, `last_port` | Inclusive allocation port range on the same relay address; both at least 1024 |
| `username`, `credential` | Deployment's TURN credentials; never pass them to the page, SDP or media logs |

Use a relay you control. Both peers must use an allocation on that relay. Exchange a **complete** gathered offer and answer through the test site; don't assume arbitrary trickle ICE. The browser accepts no page-chosen STUN/TURN host, direct endpoint or private/alternate relay. Managed mode takes precedence over loopback and accepts audio/video, not SCTP. Restart after changing or removing the configuration. Click in the receiving tab to enable audio playout; a remote packet does not open an audio device on its own.

## Devices, engine and evidence

Windows x64 uses the installed Media Foundation capture/codec helpers and WinMM playout, without system FFmpeg. The first device is selected; there is no capture device picker. Windows N may lack Media Foundation; see [Windows capture](windows-media-capture.md). Linux x86-64 uses system FFmpeg and Bubblewrap for isolated video codecs and `paplay` with a local PulseAudio-compatible server for sound. If the codec cannot establish required process isolation, it refuses to run.

The [RTC document host](../src/browser/rtc_document.rs) and [peer broker](../src/browser/rtc.rs) are on the desktop side. A capture grant belongs to the active document; the bridge handles a bounded set of messages and frames. [Relay setup](../src/browser/rtc_managed.rs) lives outside the page, and [relay transport](../src/browser/rtc_relay_runtime.rs) pins socket traffic to the configured listener. The page API is narrower than arbitrary WebRTC. Simulcast, arbitrary codecs and general conferencing interoperability are not implied.

For v0.1.92, synthetic audio and video passed through an isolated TURN relay, local video painting and cross-tab exchange were tested, and the Linux and Windows distribution packages passed startup/render smoke tests. These results do not test physical cameras or microphones, remote production relays, or commercial conferencing sites.

---

[日本語](../docs-ja/webrtc.md) · [Documentation index](README.md)
