# WebRTC in Kaze

Kaze runs WebRTC in the desktop broker, not the sandboxed page process. A site cannot nominate a socket destination or start camera/microphone capture without the usual browser permission. The capture indicator remains active while capture is in use. Press it to stop. Playback requires a click in the receiving tab and a live remote track; packets cannot open an audio device on their own.

The calling profile uses PCMU mono audio and H.264 Baseline video, with SCTP data available in the same-computer test mode only. ICE is gathered to completion before exchanging the complete local description. This is not yet a drop-in implementation for conferencing sites built around other codecs, simulcast, page-selected relays or arbitrary trickle ICE.

## Same-computer testing

Set `KAZE_RTC_LOOPBACK_ORIGIN` to one exact numeric loopback HTTP(S) origin including the server's port, then launch Kaze from the same environment. For example: `KAZE_RTC_LOOPBACK_ORIGIN=http://127.0.0.1:8787`. This mode can connect local peers in the same browser profile at the opted-in origin. It cannot contact an external peer. A page at a different origin does not get a peer interface.

## Managed relay testing

Set `KAZE_RTC_MANAGED_CONFIG` to an absolute path to a local JSON file, accessible only to the account running Kaze. Keep it outside the page-worker profile and never put it in source control or a shared folder. Use file permissions of `0600` on Linux and a private ACL on Windows. Do not place credentials in page configuration, SDP or media events. The fields are:

- `site`: exact canonical HTTPS origin, without trailing slash.
- `listener`: numeric public IPv4 and UDP port of the managed TURN listener.
- `first_port`, `last_port`: the inclusive allocation range on the same relay IP, both at least 1024.
- `username`, `credential`: TURN credentials for this deployment.

Use a relay you control and configure its own peer-address policy to match the deployment. The managed mode accepts audio/video only, not SCTP data channels. Both endpoints must use an allocation on that server and exchange a complete offer and answer through the site. The browser deliberately refuses direct remote endpoints, arbitrary TURN or STUN servers, and private/alternate addresses. Restart Kaze after editing or removing the managed configuration. A configured managed origin takes precedence over loopback.

## Devices

- Windows x64 uses the packaged Media Foundation capture and video codec plus WinMM audio playback. No system FFmpeg is needed. Use the installed executable and helper files together.
- Linux x86-64 uses system FFmpeg and Bubblewrap for isolated video encoding/decoding, and `paplay` with a local PulseAudio-compatible server for remote audio playback. The codec refuses to operate if the required process isolation cannot be established.
