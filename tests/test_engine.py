from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
import unittest

import cairo

from hayate.document import Cascade, parse
from hayate.forms import form_for, request_for
from hayate.layout import Layout
from hayate.network import Loader, Page, address, http_url


class DocumentTest(unittest.TestCase):
    def test_markup_and_raw_text(self):
        doc = parse('<title>日本 &amp; web</title><p>first<div data-x=">">second</div><ul><li>a<li>b</ul>'
                    '<script>if (a < b) { x = "<p>"; }</script>')
        self.assertEqual([(node.tag, node.text()) for node in doc.children], [
            ("title", "日本 & web"), ("p", "first"), ("div", "second"), ("ul", "ab"),
            ("script", 'if (a < b) { x = "<p>"; }'),
        ])
        self.assertEqual(doc.children[2].attrs["data-x"], ">")
        self.assertEqual([item.tag for item in doc.children[3].children], ["li", "li"])

    def test_cascade_priority_and_ancestor_matching(self):
        tree = parse('<div class="outer"><div class="mid"><div class="mid">'
                     '<span id=x style="color: blue; margin: 2px 4px">test</span></div></div></div>')
        span = next(node for node in tree.walk() if node.tag == "span")
        css = Cascade(["span { color: gray } @media print { span { color: yellow !important } }"
                       "#x { color: purple } .outer > .mid span { color: green !important; font-size: 2em }"])
        style = css.style(span, {"font-size": 15, "font-family": "monospace"})
        self.assertEqual(style["color"], "green")
        self.assertEqual(style["font-size"], 30)
        self.assertEqual(style["font-family"], "monospace")
        self.assertEqual(style["margin-right"], "4px")

    def test_layout_paint_hit_and_wrapping(self):
        page = Page.from_html('<style>body { margin:0; background:#e5f2ff } p { margin:0 }</style>'
                              '<body><a id=here href="/next">first second third fourth fifth</a>'
                              '<p>日本語の表示</p></body>', "https://example.org/")
        result = Layout(page, 110).build()
        links = [item for item in result.commands if item.link and item.value.strip()]
        self.assertGreater(len({item.y for item in links}), 1)
        self.assertEqual(result.hit(links[0].x + 1, links[0].y + 1), ("https://example.org/next", False))
        self.assertEqual(result.anchors["here"], 0)
        image = cairo.ImageSurface(cairo.FORMAT_ARGB32, 110, result.height)
        result.draw(cairo.Context(image))
        self.assertTrue(any(image.get_data()))

    def test_addresses_and_form_post(self):
        self.assertEqual(address("日本 水"), "https://duckduckgo.com/html/?q=%E6%97%A5%E6%9C%AC+%E6%B0%B4")
        self.assertEqual(address("localhost:8123/path"), "http://localhost:8123/path")
        self.assertEqual(http_url("https://例え.jp/検索"), "https://xn--r8jz45g.jp/%E6%A4%9C%E7%B4%A2")
        with self.assertRaises(ValueError):
            http_url("file:///etc/passwd")
        tree = parse('<form action="/search?old=1"><input name=q></form>')
        control = next(node for node in tree.walk() if node.tag == "input")
        form = form_for(control)
        self.assertEqual(request_for("https://example.org", form, [("q", "a b")]),
                         ("https://example.org/search?q=a+b", None))
        form.attrs["method"] = "post"
        self.assertEqual(request_for("https://example.org", form, [("q", "a b")]),
                         ("https://example.org/search?old=1", b"q=a+b"))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/":
            self.send_response(302)
            self.send_header("Location", "/page")
            self.send_header("Set-Cookie", "seen=1; Path=/")
            self.end_headers()
            return
        if self.path == "/style.css":
            self.reply(200, "text/css", b"#link {color: #2255ff}")
        elif self.path == "/page" and self.headers.get("Cookie") == "seen=1":
            self.reply(200, "text/html",
                       '<meta charset="shift_jis"><title>日本</title>'
                       '<link rel=stylesheet href=/style.css><style>#link {color: green}</style>'
                       '<a id=link href=/test>テスト</a>'.encode("shift_jis"))
        else:
            self.reply(404, "text/plain", b"missing")

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.reply(200, "text/plain", body)

    def reply(self, status, media, payload):
        self.send_response(status)
        self.send_header("Content-Type", media)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, *args):
        pass


class NetworkTest(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.worker = Thread(target=self.server.serve_forever, daemon=True)
        self.worker.start()
        self.base = f"http://127.0.0.1:{self.server.server_port}"
        self.loader = Loader()

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.worker.join()

    def test_redirect_cookie_encoding_and_stylesheet_order(self):
        page = self.loader.load(self.base + "/#link")
        self.assertEqual(page.url, self.base + "/page#link")
        self.assertEqual(page.title, "日本")
        display = Layout(page, 240).build()
        link = next(item for item in display.commands if item.link)
        self.assertEqual(link.ink, "green")

    def test_post_and_http_error_body(self):
        page = self.loader.load(self.base + "/form", data=b"q=hayate")
        self.assertEqual(page.tree.text(), "q=hayate")
        page = self.loader.load(self.base + "/missing")
        self.assertEqual(page.status, "HTTP 404")
        self.assertEqual(page.tree.text(), "missing")


if __name__ == "__main__":
    unittest.main()
