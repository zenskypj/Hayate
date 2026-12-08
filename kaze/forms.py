"""Form ownership and HTTP request construction."""
from urllib.parse import urlencode, urljoin, urlsplit, urlunsplit

from .network import http_url


def form_for(node):
    parent = node.parent
    while parent and parent.tag != "form":
        parent = parent.parent
    return parent


def request_for(url, form, fields):
    action = form.attrs.get("action", "").strip()
    target = http_url(urljoin(url, action)) if action else http_url(url)
    parts = urlsplit(target)
    encoded = urlencode(fields)
    method = form.attrs.get("method", "get").strip().lower()
    if method == "post":
        if form.attrs.get("enctype", "").lower() not in {"", "application/x-www-form-urlencoded"}:
            raise ValueError("このフォームの送信形式には未対応です。")
        return target, encoded.encode("ascii")
    return urlunsplit((parts.scheme, parts.netloc, parts.path, encoded, parts.fragment)), None
