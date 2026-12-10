"""Bounded HTTP(S) loading for the document and its passive resources."""
from dataclasses import dataclass, field
from html import escape
from http.client import HTTPException
from http.cookiejar import CookieJar
import re
from threading import Event
from time import monotonic
from urllib.error import HTTPError
from urllib.parse import quote, quote_plus, urljoin, urlsplit, urlunsplit
from urllib.request import HTTPRedirectHandler, HTTPCookieProcessor, Request, build_opener

from .document import Cascade, Element, parse

HOME = "hayate:home"
HOME_HTML = """<!doctype html><title>Hayate Browser</title>
<style>
body { margin: 0; background: #f3f6fa; color: #182335 }
main { max-width: 640px; margin: 85px auto 32px; padding: 36px; background: white;
       border: 1px solid #d9e2ee }
h1 { color: #13294b; font-size: 42px; margin: 5px 0 16px }
p { line-height: 1.6 }
.label { color: #245f92; font-weight: bold }
</style>
<main><p class=label>ウェブブラウザ</p><h1>Hayate</h1>
<p>アドレスバーに URL または検索語を入力してください。</p>
<p><a href="https://example.org/">Example Domain</a> ・
<a href="https://www.w3.org/">W3C</a></p></main>
"""


def http_url(url):
    parts = urlsplit(url)
    if parts.scheme not in {"https", "http"} or not parts.hostname or parts.username is not None:
        raise ValueError("HTTP または HTTPS の URL を入力してください。")
    hostname = parts.hostname.encode("idna").decode("ascii")
    if ":" in hostname:
        hostname = "[" + hostname + "]"
    port = "" if parts.port is None else f":{parts.port}"
    return urlunsplit((parts.scheme, hostname + port,
                       quote(parts.path or "/", safe="/%:@!$&'()*+,;=-._~"),
                       quote(parts.query, safe="/?%:@!$&'()*+,;=-._~"),
                       quote(parts.fragment, safe="/?%:@!$&'()*+,;=-._~")))


def address(text):
    text = text.strip()
    if not text or text == HOME:
        return HOME
    if text.lower().startswith(("https:", "http:")):
        return http_url(text)
    if re.fullmatch(r"(?:localhost|\[[0-9a-fA-F:]+\]|[^\s/:]+\.[^\s/:]+)(?::[0-9]+)?(?:[/?#][^\s]*)?", text):
        return http_url(("http://" if text.startswith(("localhost", "127.", "[")) else "https://") + text)
    return "https://duckduckgo.com/html/?q=" + quote_plus(text)


class GuardedRedirect(HTTPRedirectHandler):
    max_redirections = 5

    def __init__(self, secure=False):
        self.secure = secure

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        newurl = http_url(newurl)
        if self.secure and not newurl.startswith("https://"):
            raise ValueError("HTTPS ページからの安全でないリソースへの転送です。")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


@dataclass
class Page:
    url: str
    title: str
    tree: Element
    cascade: Cascade
    images: dict = field(default_factory=dict)
    status: str = ""

    @classmethod
    def from_html(cls, html, url=HOME, sheets=(), images=None, status=""):
        tree = parse(html)
        styles = [element.text() for element in tree.walk() if element.tag == "style"]
        return cls.from_tree(tree, url, [*styles, *sheets], images or {}, status)

    @classmethod
    def from_tree(cls, tree, url, styles, images, status):
        title = next((node.text().strip() for node in tree.walk() if node.tag == "title"), "")
        return cls(url, title or urlsplit(url).hostname or "新しいタブ", tree, Cascade(styles), images, status)


class Cancelled(Exception):
    pass


def decode(data, headers, html=False):
    encoding = headers.get_content_charset()
    if data.startswith(b"\xef\xbb\xbf"):
        encoding = "utf-8-sig"
    elif data.startswith((b"\xff\xfe", b"\xfe\xff")):
        encoding = "utf-16"
    elif not encoding and html:
        match = re.search(rb'<meta\b[^>]*\bcharset\s*=\s*["\']?([a-zA-Z0-9_-]+)', data[:1024], re.I)
        if match:
            encoding = match[1].decode("ascii")
    try:
        return data.decode(encoding or "utf-8", errors="replace")
    except (LookupError, UnicodeError):
        return data.decode("utf-8", errors="replace")


class Loader:
    def __init__(self):
        self.cookies = CookieJar()

    def fetch(self, url, accept, limit, cancel, deadline, *, secure=False, data=None):
        if cancel.is_set():
            raise Cancelled
        timeout = min(5, deadline - monotonic())
        if timeout <= 0:
            raise TimeoutError("読み込み時間の上限に達しました。")
        opener = build_opener(GuardedRedirect(secure), HTTPCookieProcessor(self.cookies))
        request = Request(http_url(url), data=data, headers={
            "User-Agent": "HayateBrowser/0.1",
            "Accept": accept,
        })
        try:
            response = opener.open(request, timeout=timeout)
        except HTTPError as error:
            if accept.startswith("text/html"):
                response = error
            else:
                error.close()
                raise
        with response:
            body = bytearray()
            while not cancel.is_set() and monotonic() < deadline:
                chunk = response.read1(min(65536, limit + 1 - len(body)))
                if not chunk:
                    return response.url, response.headers, bytes(body), response.code
                body.extend(chunk)
                if len(body) > limit:
                    raise ValueError("読み込みサイズの上限に達しました。")
            if cancel.is_set():
                raise Cancelled
            raise TimeoutError("読み込み時間の上限に達しました。")

    def load(self, url, cancel=None, data=None):
        cancel = cancel or Event()
        if url == HOME:
            return Page.from_html(HOME_HTML)
        deadline = monotonic() + 15
        try:
            final, headers, content, code = self.fetch(
                url, "text/html,text/plain;q=0.9,*/*;q=0.1", 2 * 1024 * 1024,
                cancel, deadline, data=data,
            )
            original_fragment = urlsplit(url).fragment
            if original_fragment and not urlsplit(final).fragment:
                final += "#" + original_fragment
            media = headers.get_content_type()
            status = f"HTTP {code}" if code >= 400 else ""
            if media in {"image/png", "image/jpeg", "image/gif", "image/webp"}:
                return Page.from_html('<img src="document-image">', final, images={"document-image": content}, status=status)
            if media == "text/plain":
                return Page.from_html("<pre>" + escape(decode(content, headers)) + "</pre>", final, status=status)
            if media not in {"text/html", "application/xhtml+xml"}:
                raise ValueError(f"この形式は表示できません。({media})")
            tree = parse(decode(content, headers, html=True))
            return self.build_page(tree, final, status, cancel, deadline)
        except (OSError, ValueError, HTTPException) as error:
            return Page.from_html(
                "<title>読み込みエラー</title><h1>ページを開けませんでした</h1><p>"
                + escape(str(error)) + "</p>", url, status="読み込みエラー",
            )

    def build_page(self, tree, url, status, cancel, deadline):
        base = next((node for node in tree.walk() if node.tag == "base" and "href" in node.attrs), None)
        base_url = url
        if base:
            try:
                base_url = http_url(urljoin(url, base.attrs["href"]))
            except ValueError:
                pass
        styles, images, style_cache, image_cache = [], {}, {}, {}
        resources_left = 16
        bytes_left = 8 * 1024 * 1024
        style_bytes_left = 512 * 1024
        secure = urlsplit(url).scheme == "https"
        for node in tree.walk():
            if cancel.is_set():
                raise Cancelled
            if node.tag == "style" and node.attrs.get("media", "").lower() in {"", "all", "screen"}:
                source = node.text()[:style_bytes_left]
                styles.append(source)
                style_bytes_left -= len(source)
            is_sheet = (node.tag == "link" and "stylesheet" in node.attrs.get("rel", "").lower().split()
                        and node.attrs.get("media", "").lower() in {"", "all", "screen"}
                        and "disabled" not in node.attrs)
            if not is_sheet and node.tag != "img":
                continue
            source = node.attrs.get("href" if is_sheet else "src")
            if not source:
                continue
            try:
                target = http_url(urljoin(base_url, source))
                if secure and not target.startswith("https://"):
                    continue
                cache = style_cache if is_sheet else image_cache
                if target not in cache and resources_left > 0 and bytes_left > 0:
                    if is_sheet and not style_bytes_left:
                        continue
                    resources_left -= 1
                    _, headers, payload, _ = self.fetch(
                        target, "text/css" if is_sheet else "image/png,image/jpeg,image/gif,image/webp",
                        min(style_bytes_left if is_sheet else 2 * 1024 * 1024, bytes_left),
                        cancel, deadline, secure=secure,
                    )
                    bytes_left -= len(payload)
                    types = {"text/css"} if is_sheet else {"image/png", "image/jpeg", "image/gif", "image/webp"}
                    if headers.get_content_type() in types:
                        cache[target] = decode(payload, headers) if is_sheet else payload
                if target in cache:
                    if is_sheet:
                        css = cache[target][:style_bytes_left]
                        styles.append(css)
                        style_bytes_left -= len(css)
                    else:
                        images[source] = cache[target]
            except (OSError, ValueError, HTTPException):
                continue
        if base_url != url:
            for node in tree.walk():
                for key in ("href", "action"):
                    if key in node.attrs:
                        try:
                            node.attrs[key] = urljoin(base_url, node.attrs[key])
                        except ValueError:
                            continue
        return Page.from_tree(tree, url, styles, images, status)
