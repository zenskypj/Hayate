"""Generate and paint page display lists using native font and image primitives."""
from dataclasses import dataclass
from functools import lru_cache
import re
from urllib.parse import urljoin

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("PangoCairo", "1.0")
from gi.repository import Gdk, GdkPixbuf, GLib, Pango, PangoCairo

from .document import Element, length

WORDS = re.compile(r"[ \t\r\n\f]+|[\u3000-\u30ff\u3400-\u9fff\uac00-\ud7af]|[^ \t\r\n\f\u3000-\u30ff\u3400-\u9fff\uac00-\ud7af]+")
SIDES = ("top", "right", "bottom", "left")
MAX_HEIGHT = 350_000


@lru_cache(maxsize=512)
def color(source):
    result = Gdk.RGBA()
    return (result.red, result.green, result.blue, result.alpha) if result.parse(source) else (0, 0, 0, 0)


@dataclass(frozen=True)
class Font:
    family: str
    size: float
    weight: str
    italic: bool
    underline: bool

    @classmethod
    def from_style(cls, style):
        return cls(style.get("font-family", "sans-serif").split(",")[0].strip(" '\"") or "sans-serif",
                   style["font-size"], style.get("font-weight", ""), style.get("font-style") in {"italic", "oblique"},
                   "underline" in style.get("text-decoration", ""))

    @lru_cache(maxsize=256)
    def description(self):
        result = Pango.FontDescription()
        result.set_family(self.family)
        result.set_absolute_size(self.size * Pango.SCALE)
        if self.weight in {"bold", "bolder", "600", "700", "800", "900"}:
            result.set_weight(Pango.Weight.BOLD)
        if self.italic:
            result.set_style(Pango.Style.ITALIC)
        return result


def configure(layout, text, font):
    layout.set_font_description(font.description())
    attributes = Pango.AttrList()
    if font.underline:
        attributes.insert(Pango.attr_underline_new(Pango.Underline.SINGLE))
    layout.set_attributes(attributes)
    layout.set_text(text.replace("\0", "\ufffd"), -1)


@dataclass
class Paint:
    kind: str
    x: float
    y: float
    width: float
    height: float
    value: object
    font: Font | None = None
    ink: str = ""
    link: tuple | None = None


@dataclass
class Display:
    width: int
    height: int
    commands: list
    anchors: dict

    def hit(self, x, y):
        for command in reversed(self.commands):
            if (command.link and command.x <= x < command.x + command.width
                    and command.y <= y < command.y + command.height):
                return command.link
        return None

    def draw(self, cr):
        cr.set_source_rgb(1, 1, 1)
        cr.paint()
        pango = PangoCairo.create_layout(cr)
        left, top, right, bottom = cr.clip_extents()
        for item in self.commands:
            if not item.value or item.x + item.width < left or right < item.x or item.y + item.height < top or bottom < item.y:
                continue
            if item.kind == "text":
                rgba = color(item.ink)
                if rgba[3] or item.ink == "transparent":
                    cr.set_source_rgba(*rgba)
                else:
                    cr.set_source_rgb(0.1, 0.13, 0.18)
                configure(pango, item.value, item.font)
                cr.move_to(item.x, item.y)
                PangoCairo.show_layout(cr, pango)
            elif item.kind == "rect":
                cr.set_source_rgba(*color(item.value))
                cr.rectangle(item.x, item.y, item.width, item.height)
                cr.fill()
            elif item.kind == "image":
                cr.save()
                cr.translate(item.x, item.y)
                cr.scale(item.width / item.value.get_width(), item.height / item.value.get_height())
                Gdk.cairo_set_source_pixbuf(cr, item.value, 0, 0)
                cr.paint()
                cr.restore()


def decode_image(payload):
    if payload.startswith(b"\x89PNG\r\n\x1a\n"):
        kind = "png"
    elif payload.startswith(b"\xff\xd8\xff"):
        kind = "jpeg"
    elif payload.startswith((b"GIF87a", b"GIF89a")):
        kind = "gif"
    elif payload.startswith(b"RIFF") and payload[8:12] == b"WEBP":
        kind = "webp"
    else:
        return None

    def limit(loader, width, height):
        scale = min(1, 1200 / max(1, width), 1200 / max(1, height))
        loader.set_size(max(1, int(width * scale)), max(1, int(height * scale)))

    try:
        loader = GdkPixbuf.PixbufLoader.new_with_type(kind)
        loader.connect("size-prepared", limit)
        try:
            loader.write(payload)
        finally:
            loader.close()
        return loader.get_pixbuf()
    except GLib.Error:
        return None


class Layout:
    def __init__(self, page, width, zoom=1.0):
        self.page = page
        self.width = max(1, width)
        self.zoom = zoom
        context = PangoCairo.FontMap.get_default().create_context()
        self.measurement = Pango.Layout.new(context)
        self.measure = lru_cache(maxsize=4096)(self.measure_text)
        self.commands = []
        self.anchors = {}
        self.images = {}
        self.remaining = 45_000

    def measure_text(self, text, font):
        configure(self.measurement, text, font)
        width, height = self.measurement.get_pixel_size()
        return width, height, self.measurement.get_baseline() / Pango.SCALE

    def build(self):
        css_width = self.width / self.zoom
        root = Flow(self, 0, 0, css_width, {})
        for child in self.page.tree.children:
            root.visit(child, {"font-size": 16}, None)
        root.flush()
        return Display(self.width, min(MAX_HEIGHT, max(1, int(root.y + 1))), self.commands, self.anchors)

    def block(self, node, style, x, y, available, link):
        size = style["font-size"]
        margin = [max(-500, min(2000, length(style.get("margin-" + side), size, available))) for side in SIDES]
        padding = [max(0, min(1000, length(style.get("padding-" + side), size, available))) for side in SIDES]
        border = [max(0, min(48, length(style.get(f"border-{side}-width", style.get("border-width")), size))) for side in SIDES]
        box_padding = [pad + edge for pad, edge in zip(padding, border)]
        available_width = max(1, available - margin[1] - margin[3] - box_padding[1] - box_padding[3])
        width = length(style.get("width"), size, available, available_width)
        width = min(width, length(style.get("max-width"), size, available, width))
        width = min(max(1, width), 10000)
        box_width = width + box_padding[1] + box_padding[3]
        space = max(0, available - box_width - margin[1] - margin[3])
        if style.get("margin-left") == "auto":
            margin[3] += space / 2 if style.get("margin-right") == "auto" else space
        left, top = x + margin[3], y + margin[0]
        background = Paint("rect", left, top, box_width, 0, style.get("background-color"))
        self.commands.append(background)
        flow = Flow(self, left + box_padding[3], top + box_padding[0], width, style)
        if style.get("display") == "list-item":
            parent = node.parent
            marker = "•"
            if parent and parent.tag == "ol":
                marker = str(1 + sum(isinstance(sibling, Element) and sibling.tag == "li"
                                     for sibling in parent.children[:parent.children.index(node)])) + "."
            font = Font.from_style(style)
            marker_width, height, _ = self.measure(marker, font)
            self.commands.append(Paint("text", flow.x - marker_width - 7, flow.y,
                                       marker_width, height, marker, font, style.get("color", "#182335")))
        for child in node.children:
            flow.visit(child, style, link)
        flow.flush()
        min_height = max(0, min(5000, length(style.get("height"), size)))
        background.height = max(min_height + box_padding[0], flow.y - top) + box_padding[2]
        edges = [
            (left, top, box_width, border[0]), (left + box_width - border[1], top, border[1], background.height),
            (left, top + background.height - border[2], box_width, border[2]), (left, top, border[3], background.height),
        ]
        for side, edge, box in zip(SIDES, border, edges):
            if edge:
                ink = style.get(f"border-{side}-color", style.get("border-color", style.get("color", "#182335")))
                self.commands.append(Paint("rect", *box, ink))
        return top + background.height + margin[2]


class Flow:
    def __init__(self, engine, x, y, width, style):
        self.engine = engine
        self.x, self.y, self.width = x, y, width
        self.align = style.get("text-align")
        self.line = []
        self.used = 0
        self.space = None

    def flush(self, minimum=0):
        used, self.used = self.used, 0
        entries, self.line = self.line, []
        self.space = None
        if not entries:
            self.y += minimum
            return
        ascent = max(baseline for _, baseline, _ in entries)
        descent = max(item.height - baseline for item, baseline, _ in entries)
        line_height = max(minimum, ascent + descent, *(minimum for _, _, minimum in entries))
        extra = max(0, self.width - used)
        offset = extra / 2 if self.align == "center" else extra if self.align == "right" else 0
        for command, baseline, _ in entries:
            command.x += self.x + offset
            command.y = self.y + (line_height - ascent - descent) / 2 + ascent - baseline
            self.engine.commands.append(command)
        self.y += line_height

    def add(self, drawing, baseline, height=0, wrap=True):
        gap = self.space[0] if self.space and self.line else 0
        if wrap and self.line and self.used + gap + drawing.width > self.width:
            self.flush()
            gap = 0
        if gap:
            width, baseline_space, height_space, font, ink, link = self.space
            self.line.append((Paint("text", self.used, 0, width, height_space, " ", font, ink, link),
                              baseline_space, height_space))
        self.space = None
        self.used += gap
        drawing.x = self.used
        self.line.append((drawing, baseline, height))
        self.used += drawing.width

    def text(self, value, style, link):
        font = Font.from_style(style)
        ink = style.get("color", "#182335")
        line_height = style.get("line-height", "1.25")
        if re.fullmatch(r"\d*\.?\d+", line_height):
            line_height = float(line_height) * font.size
        else:
            line_height = length(line_height, font.size, default=font.size * 1.25)
        line_height = min(500, line_height)
        pre = style.get("white-space") in {"pre", "pre-wrap"}
        for token in re.finditer(r"[^\n]+|\n" if pre else WORDS, value):
            if self.y >= MAX_HEIGHT or self.engine.remaining <= 0:
                return
            self.engine.remaining -= 1
            word = token[0]
            if pre and word == "\n":
                self.flush(line_height)
                continue
            if not pre and word[0] in " \t\r\n\f":
                width, height, baseline = self.engine.measure(" ", font)
                self.space = (width, baseline, height, font, ink, link)
                continue
            for start in range(0, len(word), 4096):
                chunk = word[start:start + 4096]
                width, height, baseline = self.engine.measure(chunk, font)
                self.add(Paint("text", 0, 0, width, height, chunk, font, ink, link), baseline, line_height,
                         wrap=style.get("white-space") not in {"pre", "nowrap"})

    def visit(self, node, parent_style, link):
        if self.y >= MAX_HEIGHT or self.engine.remaining <= 0:
            return
        if isinstance(node, str):
            self.text(node, parent_style, link)
            return
        self.engine.remaining -= 1
        style = self.engine.page.cascade.style(node, parent_style)
        display = style.get("display", "inline")
        if display == "none":
            return
        block = display in {"block", "list-item", "table", "flex", "grid", "flow-root"}
        if block:
            self.flush()
        anchor = node.attrs.get("id") or (node.attrs.get("name") if node.tag == "a" else None)
        if anchor:
            self.engine.anchors.setdefault(anchor, self.y)
        if node.tag == "br":
            self.flush(style["font-size"] * 1.25)
        elif node.tag == "img":
            self.image(node, style, link)
        elif node.tag in {"input", "textarea", "select", "button"}:
            if node.attrs.get("type", "").lower() != "hidden":
                action = (node, False)
                self.text(control_label(node), {**style, "color": "#17549b", "text-decoration": "underline"}, action)
        else:
            if node.tag == "a" and "href" in node.attrs:
                try:
                    link = (urljoin(self.engine.page.url, node.attrs["href"]), node.attrs.get("target", "").lower() == "_blank")
                except ValueError:
                    link = None
            if block:
                self.y = self.engine.block(node, style, self.x, self.y, self.width, link)
            else:
                for child in node.children:
                    self.visit(child, style, link)

    def image(self, node, style, link):
        key = node.attrs.get("src", "")
        payload = self.engine.page.images.get(key)
        if key not in self.engine.images:
            self.engine.images[key] = decode_image(payload) if payload else None
        pixbuf = self.engine.images[key]
        if not pixbuf:
            self.text(node.attrs.get("alt", ""), style, link)
            return
        natural_width, natural_height = pixbuf.get_width(), pixbuf.get_height()
        width = length(style.get("width", node.attrs.get("width")), style["font-size"], self.width, natural_width)
        height = length(style.get("height", node.attrs.get("height")), style["font-size"],
                        default=natural_height * width / natural_width)
        if width > self.width:
            height *= self.width / width
            width = self.width
        if width > 0 and height > 0:
            height = min(4096, height)
            self.add(Paint("image", 0, 0, width, height, pixbuf, link=link), height)


def control_label(node):
    kind = node.attrs.get("type", "").lower()
    label = node.text().strip() if node.tag == "button" else ""
    label = label or node.attrs.get("placeholder") or node.attrs.get("name")
    if kind not in {"password", "hidden"}:
        label = label or node.attrs.get("value")
    return "[ " + (label or ("送信" if kind == "submit" else "入力")) + " ]"
