# Integrations: extensions, site apps and AI

## Extensions

1. Open an extension's listing on Firefox Add-ons or the Chrome Web Store. **拡張機能を保存** saves the package; **拡張機能をインストール** requests installation. Saving alone does not enable it.
2. Read the requested sites and API permissions. Allow only an extension you trust. Optional permissions are not granted by this installation flow. Use `hayate:extensions` to enable, disable or remove entries; an update requesting more rights may be left disabled pending review.
3. Check the exact operation on a test page. MV2/MV3 manifest inspection, matching top-level content scripts, some background execution and static declarativeNetRequest have implementations. This does not imply full compatibility with either store or every extension.

The store installer verifies package identity and signatures. Content scripts have a separate JavaScript world but share the page DOM. Background work is attached to a document, not a persistent cross-tab service. Blocking webRequest is wired to selected resource paths; it does not cover all page fetch/XHR or CSS backgrounds. Several API names exist without full behavior, including parts of tabs, alarms, privacy, DNS, ports and storage-area separation. Popup UI and automatic update support are not equivalent to a production extension platform.

For local work on your own code: `hayate --inspect-extension ./my-extension` examines the manifest; `hayate --run-extension ./my-extension` exercises its background path in isolation. Do not use this command to run untrusted packages. `hayate --list-extensions` emits JSON, and `--enable-extension`, `--disable-extension` and `--remove-extension` take `<chrome|firefox> <id>`.

## Site apps

The browser can read a supported web app manifest and register the site in **サイトアプリを管理**. Use it as a launch/organization feature. Service Worker registration is not supported; a registered entry does not give offline behavior, background sync or push.

## AI sidebar

Enable **AI サイドバー** in settings, open the toolbar AI button, then choose a provider. For local Ollama/LM Studio or an OpenAI-compatible service, enter the endpoint you actually control or intend to trust; for a remote API, enter its key and select a model, or enter the model ID if there is no list. CLI integrations invoke a configured executable. For ChatGPT sign-in choose **ChatGPT で続行** and complete authorization in an external browser; do not assume it is the same credential flow as OpenAI API keys.

Your prompt and content you deliberately include can be sent to the chosen endpoint or passed to the chosen CLI. Check what is attached, especially page text or credentials. A localhost endpoint can still use a remote backend. Credentials are separate from the renderer, with DPAPI protection on Windows and user-private agent configuration on Linux. The sidebar is disabled in private windows. Provider names in the UI are configuration options, not a guarantee of service availability, pricing or model access.

Implementation: [extensions](../src/extensions), [extension API](../src/js/runtime/extensions_api.rs), [site app registry](../src/browser/apps.rs), [AI panel](../src/desktop/agent_ui.rs), [API transport](../src/desktop/agent_client.rs), [CLI](../src/desktop/agent_cli.rs).

---

[日本語](../docs-ja/integrations.md) · [Documentation index](README.md)
