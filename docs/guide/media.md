# Media and calls

[日本語](../../docs-ja/guide/media.md) · [User guide](README.md)

Treat **playing a file**, **capturing a local device**, and **talking to someone remotely** as separate tests. A successful local preview doesn't establish that another person can hear or see you.

## Check sound and video before the call

1. Try a short clip on a trusted site. If nothing starts, click Play rather than assuming autoplay works. Check the player's mute and volume controls, then the OS output volume and selected speakers or headphones.
2. Use a trusted HTTPS page for a local camera or microphone check. Bring its tab to the foreground and request the device from the page. Allow only the device you meant to use when **Site permissions** (サイトの権限) appears.
3. Check for movement on the preview or record a short sound you don't mind sharing with the test page. If the permission prompt never appears, check the site's saved decision and the OS settings. Close other apps using the device if needed. The current Windows capture uses the first device without a Hayate device picker; Windows N may lack the media components.
4. After testing, use **Stop camera** (カメラを停止), **Stop microphone** (マイクを停止), or **Stop camera and microphone** (カメラ・マイクを停止) when shown in the toolbar. To require a prompt next time, change the site's saved decision back to **Ask** (確認する).

## Use another browser for the meeting if you need a reliable fallback

Hayate's remote call support is experimental and isn't turned on for normal sites by default. A managed test deployment must be set up by its operator. The project has tested synthetic data and media in controlled setups; this doesn't mean a physical device or commercial conferencing site was tested. Before class, an interview, or any meeting you can't miss, use a browser supported by the service. Try Hayate separately rather than spending the meeting time troubleshooting it.

If you're helping an operator diagnose a test call, report which part worked: playback, local preview, local recording, receiving the other side, or sending to the other side. A receiver may need to click its tab before audio plays. Keep meeting links and recorded faces/voices out of reports. See [media implementation and test boundaries](../webrtc.md) for the operator-side prerequisites.
