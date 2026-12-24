// Shared by the Window and Worker XHR implementations. A BOM takes
// precedence over an override, which takes precedence over Content-Type.
const Decoder = TextDecoder;
function xhrCharset(mime) {
    const match = /;[\t ]*charset[\t ]*=[\t ]*(?:"([^"]*)"|([^;\t ]+))/i.exec(mime || "");
    return match ? (match[1] || match[2] || "").trim().toLowerCase() : "";
}
function xhrDecode(buffer, override, contentType) {
    const bytes = new Uint8Array(buffer);
    let label = xhrCharset(override) || xhrCharset(contentType) || "utf-8";
    if (bytes[0] === 0xff && bytes[1] === 0xfe) label = "utf-16le";
    else if (bytes[0] === 0xfe && bytes[1] === 0xff) label = "utf-16be";
    else if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) label = "utf-8";
    if (["csiso2022kr", "hz-gb-2312", "iso-2022-cn", "iso-2022-cn-ext",
         "iso-2022-kr", "replacement"].includes(label)) return bytes.length ? "\uFFFD" : "";
    let decoder;
    try { decoder = new Decoder(label); }
    catch (_) { decoder = new Decoder(); }
    return decoder.decode(bytes);
}
