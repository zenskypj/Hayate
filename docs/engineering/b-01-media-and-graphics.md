# B.1 Pixels, microphone samples and WebRTC

[日本語](../../docs-ja/engineering/b-01-media-and-graphics.md) · [Documentation](../README.md)

A visible camera preview, an audible recording and a working two-peer call are three different observations. The preview establishes that a capture sample reached a renderer. A recording also establishes that samples can be serialized into a playable artifact. A call requires media negotiation, packet transport, receive-side decoding and a sink. Debug from the first stage with missing evidence; do not use one outcome as proof of another.

## From layout to the screen

A layout is geometry: a box can be 130 CSS pixels wide even if no image buffer has yet been allocated. Rasterization answers a different question: which color belongs in each buffer pixel? In [`raster.rs`](../../src/raster.rs), `Frame` holds an immutable layout snapshot also used for hit-testing and search. Drawing clips to the viewport, translates by negative scroll, scales and paints via Cairo. The page engine can emit an ARGB32 viewport tile, while the desktop presents it. PNG export is evidence of an image-rendering path, not of focus, scrolling or widget interaction.

```text
DOM + styles -> layout snapshot -> Cairo paint -> bounded viewport tile -> desktop
                                    |
                                    +-> rendered PNG/PDF through export paths
```

For a 1,280 × 720 ARGB32 tile, the raw payload is (1,280 × 720 × 4 = 3,686,400) bytes, or about 3.52 MiB. At 16 × 1,024 × 1,024 pixels, the implementation's limit corresponds to 64 MiB of raw pixels. That ceiling is not a process memory budget: the surface, copied tile, serialization and retained page resources can coexist. Pixel formats also matter: a tile isn't an RGB PNG, and the native byte order of ARGB32 is not established by reading the letters left-to-right.

## From a device to a track

A capture grant is attached to the active document, not to a camera forever. Browser permission and OS access are distinct. The browser captures and names the track; asynchronous deliveries are matched back to the requesting tab, worker, document and track. A provider that finishes after navigation cannot thereby authorize the new page. A stop operation revokes the live grant; already-buffered data and future authorization are different concepts. The binding and irreversible revocation are covered by named tests in [`rtc_audio_io.rs`](../../src/browser/rtc_audio_io.rs) and [`rtc_tracks.rs`](../../src/browser/rtc_tracks.rs).

The contract in [`permissions.rs`](../../src/browser/permissions.rs) is fixed and intentionally modest:

| Boundary | Raw sample contract | What it does not specify |
| --- | --- | --- |
| Camera | 320 × 240 RGB, cadence capped at 8 frames/s | USB format, H.264 bitrate, GPU use |
| Microphone | 16 kHz mono, signed 16-bit PCM, 100 ms chunks | Audio device's native rate or the negotiated wire codec |

One RGB frame is (320 × 240 × 3 = 230,400) bytes; eight per second yield 1,843,200 B/s before encoding or copying. The microphone delivers (16,000 / 10 = 1,600) samples per 100 ms, or 3,200 bytes per chunk. Neither number predicts TURN bandwidth. A raw PCM chunk is not an RTP packet: the PCMU path changes representation and timing before transport.

On Windows x64, Media Foundation helpers provide capture and codec work and WinMM provides playout. Device selection uses the first listed device; Windows N can lack Media Foundation components. On Linux x86-64, Hayate uses system FFmpeg and Bubblewrap for isolated video codecs and `paplay` with a local PulseAudio-compatible server for playout; if required codec isolation cannot be established, it refuses that path. See [Windows capture](../windows-media-capture.md), [Linux codec](../../src/browser/rtc_linux_codec.rs), [Linux playout](../../src/browser/rtc_linux_playout.rs) and [WinMM](../../src/browser/rtc_wave_out.rs).

## Signaling is not delivery

An application exchanges a description of available tracks and transport parameters. The desktop [document host](../../src/browser/rtc_document.rs) and [peer broker](../../src/browser/rtc.rs) control which parameters result in transport and which capture source can feed an outgoing track. Site JavaScript is not a general-purpose socket configuration interface. Default mode does not expose the experimental peer interface. The exact numeric loopback opt-in covers same-computer, same-profile fixtures and SCTP data channels. Managed mode is separate: one approved HTTPS origin and one TURN UDP IPv4 listener plus an allocation port range, with remote audio/video only. It is not arbitrary page-selected ICE infrastructure or full conferencing support. Audio playout requires interaction in the receiving tab.

```text
capture -> bound local track -> codec -> RTP -> allowed transport
                                                  |
  video paint / audio playout <- decode <- reassembly <- receive
```

The [H.264 path](../../src/browser/rtc_video.rs) accepts bounded Annex B input. A receiver reconstructs an access unit from packet fragments; it does not decode every packet as if it were an independent frame. The tests cover sequence wrap and reject gaps, oversized units and incomplete fragments. The 512 KiB access-unit limit and independent fragmentation limits are receiver resource bounds, not a claim that all normally encoded access units reach 512 KiB.

## A controlled diagnostic progression

1. Start with the synthetic local fixture from [Media capture and experimental WebRTC](../webrtc.md), including its disabled case. An absent API in default mode is expected. A cross-tab exchange proves data delivery for that fixture, not audio.
2. For video, record separately whether a synthetic input sample arrives, the encoded frames are negotiated, and a specific color/pattern paints at the receiving sink. Preserve which platform and helper build ran.
3. For sound, distinguish receive packets, PCM reconstruction and playback after a click. A silent headless host can still exercise the first two stages. Do not substitute a production conference or physical device for an automated synthetic fixture.

The documented v0.1.92 [media test evidence](../webrtc.md#devices-engine-and-evidence) covers synthetic audio/video through an isolated relay alongside local/cross-tab checks. It does not establish physical-device compatibility, remote production relay behavior, arbitrary codecs or commercial calling-site interoperability.

**Exercises.** (1) A fixture exchanges text but draws no remote video. List the next three independent observations before declaring a transport failure. (2) How large are two retained 1,280 × 720 tiles in MiB? (3) If the audio clock sample count is correct but there is no sound before the receiving tab is clicked, which test has *not* yet run? Answers: negotiation/encoded output, receive/reassembly, and decode/paint are distinct checks; about 7.03 MiB of raw pixels; playout after interaction has not yet been demonstrated.
