// Shared by the Window and Worker XHR implementations. A BOM takes
// precedence over an override, which takes precedence over Content-Type.
const Decoder = TextDecoder;
function xhrCharset(mime) {
    const match = /;[\t ]*charset[\t ]*=[\t ]*(?:"([^"]*)"|([^;\t ]+))/i.exec(mime || "");
    return match ? (match[1] || match[2] || "").trim().toLowerCase() : "";
}
function xhrDecoder(bytes, override, contentType) {
    let label = xhrCharset(override) || xhrCharset(contentType) || "utf-8";
    if (bytes[0] === 0xff && bytes[1] === 0xfe) label = "utf-16le";
    else if (bytes[0] === 0xfe && bytes[1] === 0xff) label = "utf-16be";
    else if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) label = "utf-8";
    if (["csiso2022kr", "hz-gb-2312", "iso-2022-cn", "iso-2022-cn-ext",
         "iso-2022-kr", "replacement"].includes(label)) {
        let emitted = false;
        return {decode(chunk) {
            if (emitted || !chunk || !chunk.length) return "";
            emitted = true;
            return "\uFFFD";
        }};
    }
    try { return new Decoder(label); }
    catch (_) { return new Decoder(); }
}
function xhrDecode(buffer, override, contentType) {
    const bytes = new Uint8Array(buffer);
    return xhrDecoder(bytes, override, contentType).decode(bytes);
}

// Defer choosing the encoding only while the prefix could still be a BOM.
// Keep one decoder per response so a chunk boundary cannot corrupt a character.
async function xhrReadText(reply, override, progress) {
    if (!reply.body) return "";
    const reader = reply.body.getReader();
    const mime = reply.headers.get("content-type");
    let decoder, prefix, loaded = 0, text = "";
    try {
        while (true) {
            const part = await reader.read();
            if (part.done) break;
            let bytes = part.value;
            loaded += bytes.byteLength;
            if (!decoder) {
                if (prefix) {
                    const joined = new Uint8Array(prefix.length + bytes.length);
                    joined.set(prefix);
                    joined.set(bytes, prefix.length);
                    bytes = joined;
                    prefix = undefined;
                }
                if ((bytes.length === 1 && (bytes[0] === 0xff || bytes[0] === 0xfe)) ||
                    (bytes[0] === 0xef && (bytes.length === 1 || (bytes.length === 2 && bytes[1] === 0xbb)))) {
                    prefix = bytes;
                } else {
                    decoder = xhrDecoder(bytes, override, mime);
                }
            }
            if (decoder) text += decoder.decode(bytes, {stream: true});
            if (!progress(text, loaded)) return;
        }
        if (prefix) return xhrDecoder(prefix, override, mime).decode(prefix);
        return text + (decoder ? decoder.decode() : "");
    } finally {
        reader.releaseLock();
    }
}
