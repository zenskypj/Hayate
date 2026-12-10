"""HTML tree construction and the supported CSS cascade."""
from dataclasses import dataclass, field
from html import unescape
from math import isfinite
import re

VOID = set("area base br col embed hr img input link meta param source track wbr".split())
RAW = {"script", "style", "textarea", "title"}
BLOCK = set("address article aside blockquote div dl dt dd fieldset figure figcaption footer form h1 h2 h3 h4 h5 h6 header hr li main nav ol p pre section table ul".split())
ATTRIBUTE = re.compile(r"""([^\s=/'"<>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?""")
TAG = re.compile(r"""</?([a-zA-Z][\w:-]*)\b((?:[^"'<>]|"[^"]*"|'[^']*')*)>""")


@dataclass(eq=False)
class Element:
    tag: str
    attrs: dict = field(default_factory=dict)
    children: list = field(default_factory=list)
    parent: "Element | None" = None

    def walk(self):
        pending = [self]
        while pending:
            node = pending.pop()
            yield node
            pending.extend(child for child in reversed(node.children) if isinstance(child, Element))

    def text(self):
        pending = list(reversed(self.children))
        result = []
        while pending:
            child = pending.pop()
            if isinstance(child, str):
                result.append(child)
            else:
                pending.extend(reversed(child.children))
        return "".join(result)


def parse(source):
    root = Element("#document")
    stack = [root]
    cursor = 0
    nodes = 0
    while cursor < len(source) and nodes < 50_000:
        if source.startswith("<!--", cursor):
            end = source.find("-->", cursor + 4)
            cursor = len(source) if end < 0 else end + 3
            continue
        if source.startswith(("<!", "<?"), cursor):
            end = source.find(">", cursor + 2)
            cursor = len(source) if end < 0 else end + 1
            continue
        match = TAG.match(source, cursor)
        if not match:
            end = source.find("<", cursor + 1)
            end = len(source) if end < 0 else end
            stack[-1].children.append(unescape(source[cursor:end]))
            cursor = end
            nodes += 1
            continue
        tag, attributes = match.groups()
        tag = tag.lower()
        closing = source[cursor + 1] == "/"
        cursor = match.end()
        if closing:
            for index in range(len(stack) - 1, 0, -1):
                if stack[index].tag == tag:
                    del stack[index:]
                    break
            continue
        implied = {"li": {"li"}, "dt": {"dt", "dd"}, "dd": {"dt", "dd"},
                   "td": {"td", "th"}, "th": {"td", "th"}, "tr": {"td", "th", "tr"},
                   "option": {"option"}}
        boundary = {"li": {"ol", "ul"}, "dt": {"dl"}, "dd": {"dl"},
                    "td": {"tr"}, "th": {"tr"}, "tr": {"table"}, "option": {"select"}}
        if tag in BLOCK or tag in implied:
            for index in range(len(stack) - 1, 0, -1):
                previous = stack[index].tag
                if previous in implied.get(tag, ()) or (tag in BLOCK and previous == "p"):
                    del stack[index:]
                    if tag != "tr" or previous == "tr":
                        break
                if previous in boundary.get(tag, ()):
                    break
        attrs = {}
        for key, *values in ATTRIBUTE.findall(attributes):
            attrs.setdefault(key.lower(), unescape(next((value for value in values if value), "")))
        if len(stack) >= 128:
            continue
        node = Element(tag, attrs, parent=stack[-1])
        stack[-1].children.append(node)
        nodes += 1
        if tag in RAW:
            end = re.compile(r"</" + tag + r"\s*>", re.I).search(source, cursor)
            value = source[cursor:end.start() if end else len(source)]
            node.children.append(unescape(value) if tag in {"title", "textarea"} else value)
            cursor = end.end() if end else len(source)
        elif tag not in VOID:
            stack.append(node)
    return root


DEFAULTS = """
head, title, meta, link, style, script, template, svg, iframe, object, embed, [hidden] { display:none }
html, body, address, article, aside, div, dl, dt, dd, fieldset, figure, figcaption, footer, form,
header, hr, main, nav, section, details, summary, table, caption, tbody, thead, tfoot, tr { display:block }
body { margin: 16px }
p, blockquote, pre, ul, ol { display:block; margin: 12px 0 }
ul, ol { padding-left: 25px }
li { display:list-item }
td, th { padding-right: 16px }
h1 { display:block; font-size: 2em; margin: 0.55em 0; font-weight:bold }
h2 { display:block; font-size: 1.55em; margin: 0.6em 0; font-weight:bold }
h3, h4, h5, h6 { display:block; margin: 0.65em 0; font-weight:bold }
b, strong, th { font-weight:bold }
i, em { font-style:italic }
a[href] { color: #1859b3; text-decoration:underline }
pre, code, kbd { font-family:monospace }
pre { white-space:pre }
hr { border: 1px solid #b8bec8; margin:12px 0 }
"""

CSS_TOKEN = re.compile(r""""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[{};]""", re.S)
SIMPLE = re.compile(r"^(\*|[\w-]+)?((?:[.#][\w-]+|\[[\w-]+\])*)$")
PART = re.compile(r"([.#])([\w-]+)|\[([\w-]+)\]")
INHERITED = set("color font-family font-size font-weight font-style line-height text-align white-space text-decoration".split())


def rules(sheet):
    depth = start = body_start = 0
    head = ""
    sheet = re.sub(r"/\*.*?(?:\*/|\Z)", " ", sheet, flags=re.S)
    for match in CSS_TOKEN.finditer(sheet):
        token = match[0]
        if token == "{" and depth == 0:
            head = sheet[start:match.start()].strip()
            body_start = match.end()
        if token == "{":
            depth += 1
        elif token == "}":
            if depth == 1 and head and not head.startswith("@"):
                yield head, sheet[body_start:match.start()]
            depth = max(0, depth - 1)
            if not depth:
                start = match.end()
        elif token == ";" and not depth:
            start = match.end()


def declarations(source):
    result = {}
    for part in source.split(";"):
        name, sep, value = part.partition(":")
        name = name.strip().lower()
        value = value.strip()
        if not sep or not name or not value:
            continue
        value, important = re.subn(r"\s*!important\s*$", "", value, flags=re.I)
        expanded = {name: value}
        if name in {"margin", "padding", "border-width", "border-color"}:
            values = value.split()
            if 1 <= len(values) <= 4:
                top = values[0]
                right = values[1] if len(values) > 1 else top
                bottom = values[2] if len(values) > 2 else top
                left = values[3] if len(values) > 3 else right
                prefix, _, suffix = name.partition("-")
                expanded = {"-".join(filter(None, (prefix, side, suffix))): item
                            for side, item in zip(("top", "right", "bottom", "left"), (top, right, bottom, left))}
        if name == "background" and not value.lower().startswith(("url(", "linear-gradient(")):
            expanded["background-color"] = value
        if name == "border":
            for token in re.findall(r"[\w.#%+-]+(?:\([^)]*\))?", value):
                if token == "none":
                    expanded["border-width"] = "0"
                elif re.fullmatch(r"[\d.]+(?:px|em)?", token):
                    expanded["border-width"] = token
                elif token not in {"solid", "dashed", "dotted", "double", "hidden"}:
                    expanded["border-color"] = token
        for prop, item in expanded.items():
            if prop not in result or important >= result[prop][1]:
                result[prop] = (item, important)
    return result


def selector(source):
    parts = re.findall(r"[^\s>]+|>", source.strip())
    if not parts or parts[0] == ">" or parts[-1] == ">":
        return None
    chain = []
    specificity = [0, 0, 0]
    direct = False
    for part in parts:
        if part == ">":
            if direct:
                return None
            direct = True
            continue
        match = SIMPLE.fullmatch(part)
        if not match:
            return None
        tag, qualifiers = match.groups()
        checks = PART.findall(qualifiers)
        specificity[0] += sum(kind == "#" for kind, _, _ in checks)
        specificity[1] += sum(kind != "#" for kind, _, _ in checks)
        specificity[2] += bool(tag and tag != "*")
        chain.append((tag, checks, direct))
        direct = False
    return tuple(specificity), chain


def matches(node, chain):
    # Carry all matching ancestors forward so a later descendant test can backtrack.
    candidates = [node]
    for index in range(len(chain) - 1, -1, -1):
        tag, checks, _ = chain[index]
        next_candidates = []
        seen = set()
        for candidate in candidates:
            while candidate and candidate not in seen:
                seen.add(candidate)
                if (not tag or tag == "*" or candidate.tag == tag.lower()) and all(
                    candidate.attrs.get("id") == value if kind == "#" else
                    value in candidate.attrs.get("class", "").split() if kind == "." else
                    attr.lower() in candidate.attrs for kind, value, attr in checks
                ):
                    if index == 0:
                        return True
                    next_candidates.append(candidate.parent)
                if index == len(chain) - 1 or chain[index + 1][2]:
                    break
                candidate = candidate.parent
        candidates = next_candidates
    return False


class Cascade:
    def __init__(self, sheets=()):
        self.rules = {}
        count = 0
        for origin, sheet in [(0, DEFAULTS), *((1, sheet) for sheet in sheets)]:
            for head, body in rules(sheet):
                if count >= 5000:
                    break
                props = declarations(body)
                for item in head.split(","):
                    parsed = selector(item)
                    if parsed and count < 5000:
                        specificity, chain = parsed
                        count += 1
                        tag, checks, _ = chain[-1]
                        key = next(("#" + value for kind, value, _ in checks if kind == "#"), None)
                        if key is None:
                            key = next(("." + value for kind, value, _ in checks if kind == "."), None)
                        if key is None:
                            key = tag.lower() if tag else "*"
                        self.rules.setdefault(key, []).append((origin, specificity, chain, props, count))

    def style(self, node, parent):
        result = {key: value for key, value in parent.items() if key in INHERITED}
        priorities = {}
        keys = {"*", node.tag, "#" + node.attrs.get("id", "")}
        keys.update("." + item for item in node.attrs.get("class", "").split())
        for key in keys:
            for origin, specificity, chain, props, order in self.rules.get(key, ()):
                if matches(node, chain):
                    for prop, (value, important) in props.items():
                        priority = (important, origin, 0, specificity, order)
                        if priority >= priorities.get(prop, ()):
                            priorities[prop] = priority
                            result[prop] = value
        for prop, (value, important) in declarations(node.attrs.get("style", "")).items():
            if (important, 1, 1, (), 0) >= priorities.get(prop, ()):
                result[prop] = value
        size = length(result.get("font-size"), parent.get("font-size", 16), default=16)
        result["font-size"] = max(6, min(128, size))
        return result


def length(value, base, percent=None, default=0):
    if isinstance(value, (float, int)):
        return value
    match = re.fullmatch(r"([+-]?(?:\d+(?:\.\d*)?|\.\d+))(px|em|rem|%|pt)?", value or "")
    if not match:
        return default
    number, unit = match.groups()
    factor = {"em": base, "rem": 16, "%": (base if percent is None else percent) / 100, "pt": 4/3}
    computed = float(number) * factor.get(unit, 1)
    return computed if isfinite(computed) else default
