# Troubleshooting

Start with an exact version, OS, package type and a small trustworthy page. Change one condition at a time. Do not reset or delete your normal profile simply to reproduce a problem.

| Symptom | Start here |
| --- | --- |
| AppImage will not start | Verify the hash, executable bit and architecture. If FUSE is the issue, try `--appimage-extract-and-run`. If the worker cannot create Landlock isolation, use a supported kernel and environment; do not remove the boundary. |
| Windows installed but blank or closes | Start the installed program instead of copying just the EXE. From the installed `bin` directory, use `hayate.exe --check-page-sandbox` to validate the AppContainer worker. Record the actual error and package version. |
| One site stalls, looks wrong or fails to sign in | Check whether a simple HTTPS page opens, then compare a normal window and a fresh private window. They deliberately do not share login cookies or extensions. Distinguish HTTP/TLS errors and server challenges from layout/JS problems. Don't include account secrets in a report. |
| Content is stale | Clear the HTTP cache and reload with Ctrl+Shift+R. This is not cookie deletion. If you want to sign out, use the site's sign-out control or delete its cookies using the site-information panel. |
| PDF opens but Find doesn't work | The PDF viewer renders page images; it cannot search PDF text. Use an external PDF reader for searchable/selectable text, forms, or password-protected documents. |
| WebGL/WebGPU fails or renders blank | Check for a compatible Vulkan adapter/driver, then reduce the test to the supported operation and distinguish API existence from a successful readback. |
| Mic or camera prompt never appears | Use the foreground tab and a trusted HTTPS or supported local test origin; check the stored site permission, OS-level access and helper availability. For Windows N see the [capture notes](windows-media-capture.md). |
| Local camera preview works but remote call fails | Capture, signaling, relay and playout are separate. Check the exact opted-in origin and restart, both endpoints' relay allocations, full gathered descriptions, codecs, and a click on the receiving tab. See [Media and WebRTC](webrtc.md). |
| An extension installed but does nothing | Check that it is enabled, the site matches its declaration and the specific API does real work. Try in a normal window; private mode doesn't run extensions. |
| AI connection shows no models or sign-in fails | Recheck the endpoint or executable and use a known model identifier if listing is unsupported. For ChatGPT login use the configured external browser. Do not paste API keys, cookies or auth callbacks into a bug report. |

## Report a useful reproduction

Write the **Hayate version, OS, install format, expected behavior, actual behavior, and shortest steps**. Include whether the problem also occurs on a local fixture and with a clean session. If a screenshot helps, redact addresses, account identity and page content. For layout issues, attach a small HTML/CSS file you may share and its viewport size rather than private source from a live site.

For unsupported CSS/JS signals, [local diagnostics](unsupported-diagnostics.md) is opt-in and off in private mode. Keep logs origin-only; paths, queries and credentials can be sensitive. Unsupported event counts are hints, not proof that Hayate caused the site's failure. For public reporting, use [GitHub Issues](https://github.com/zenskypj/Hayate/issues) after cleaning the material.

---

[日本語](../docs-ja/troubleshooting.md) · [Documentation index](README.md)
