"""Launch the desktop browser or render a document to PNG without a display."""
import argparse
from pathlib import Path

from .network import HOME, HOME_HTML, Loader, Page, address


def main():
    parser = argparse.ArgumentParser(prog="hayate")
    parser.add_argument("url", nargs="*", help="open URLs in separate tabs")
    parser.add_argument("--render", type=Path, metavar="PNG", help="render a page without a display")
    parser.add_argument("--html", type=Path, metavar="FILE", help="render a local UTF-8 HTML file")
    parser.add_argument("--width", type=int, default=1000, help="PNG width in pixels")
    args = parser.parse_args()
    if args.html and not args.render:
        parser.error("--html requires --render")
    try:
        urls = [address(url) for url in args.url]
    except ValueError as error:
        parser.error(str(error))
    if not args.render:
        from .app import launch
        return launch(urls)
    if not 240 <= args.width <= 4096 or len(urls) > 1 or (args.html and urls):
        parser.error("--render takes one input and a width between 240 and 4096")
    import cairo
    from .layout import Layout

    if args.html:
        with args.html.open(encoding="utf-8") as source:
            html = source.read(2 * 1024 * 1024 + 1)
        if len(html) > 2 * 1024 * 1024:
            parser.error("HTML input exceeds the size limit")
        page = Page.from_html(html)
    elif urls and urls[0] != HOME:
        page = Loader().load(urls[0])
    else:
        page = Page.from_html(HOME_HTML)
    display = Layout(page, args.width).build()
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, args.width, min(8192, max(1, display.height)))
    display.draw(cairo.Context(surface))
    surface.write_to_png(str(args.render))
    print(f"{page.title}: {surface.get_width()} × {surface.get_height()} → {args.render}")
    return int(bool(page.status))


if __name__ == "__main__":
    raise SystemExit(main())
