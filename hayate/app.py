"""GTK desktop shell, independent of the page engine."""
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from threading import Event
from urllib.parse import unquote, urldefrag
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, GLib, Gtk

from .document import Element
from .forms import form_for, request_for
from .layout import Layout
from .network import HOME, HOME_HTML, Cancelled, Loader, Page, address, http_url


@dataclass
class Visit:
    page: Page
    scroll: float = 0


@dataclass
class Tab:
    view: object
    canvas: object
    label: object
    page: Page
    history: list = field(default_factory=list)
    index: int = 0
    zoom: float = 1
    display: object = None
    cancel: Event | None = None
    pending: str = ""
    render_source: int = 0
    target_scroll: float | None = None


class Browser(Gtk.Application):
    def __init__(self, startup=()):
        super().__init__(application_id="org.kazebrowser.Kaze")
        self.startup = startup
        self.loader = Loader()
        self.pool = ThreadPoolExecutor(max_workers=4, thread_name_prefix="hayate-http")
        self.tabs = {}
        self.connect("activate", self.activate_window)
        self.connect("shutdown", self.stop_workers)

    def stop_workers(self, _):
        for tab in self.tabs.values():
            if tab.cancel:
                tab.cancel.set()
        self.pool.shutdown(wait=False, cancel_futures=True)

    def activate_window(self, _):
        if self.get_active_window():
            self.get_active_window().present()
            return
        self.window = Gtk.ApplicationWindow(application=self, title="Hayate Browser")
        self.window.set_default_size(1060, 730)
        self.window.connect("key-press-event", self.keypress)
        shell = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        toolbar = Gtk.Box(spacing=6)
        toolbar.set_border_width(8)
        self.back = self.button("←", "戻る (Alt+←)", lambda: self.step(-1))
        self.forward = self.button("→", "進む (Alt+→)", lambda: self.step(1))
        self.reload = self.button("↻", "再読み込み (Ctrl+R)", self.refresh)
        home = self.button("⌂", "ホーム", lambda: self.navigate(self.current(), HOME))
        for button in (self.back, self.forward, self.reload, home):
            toolbar.pack_start(button, False, False, 0)
        self.entry = Gtk.Entry(placeholder_text="URL または検索語を入力")
        self.entry.set_input_purpose(Gtk.InputPurpose.URL)
        self.entry.connect("activate", self.enter_address)
        toolbar.pack_start(self.entry, True, True, 0)
        toolbar.pack_start(self.button("+", "新しいタブ (Ctrl+T)", self.new_tab), False, False, 0)
        self.notebook = Gtk.Notebook(scrollable=True)
        self.notebook.connect("switch-page", lambda *_: GLib.idle_add(self.sync))
        self.status = Gtk.Label(xalign=0, margin_start=9, margin_end=9, margin_top=4, margin_bottom=4)
        self.status.set_ellipsize(3)
        shell.pack_start(toolbar, False, False, 0)
        shell.pack_start(self.notebook, True, True, 0)
        shell.pack_end(self.status, False, False, 0)
        self.window.add(shell)
        self.window.show_all()
        for url in self.startup or (HOME,):
            self.new_tab(url)

    @staticmethod
    def button(text, tip, action):
        button = Gtk.Button(label=text, tooltip_text=tip)
        button.connect("clicked", lambda _: action())
        return button

    def current(self):
        return self.tabs.get(self.notebook.get_nth_page(self.notebook.get_current_page()))

    def new_tab(self, url=HOME):
        if len(self.tabs) >= 24:
            self.status.set_text("タブ数の上限に達しました。")
            return
        page = Page.from_html(HOME_HTML)
        canvas = Gtk.DrawingArea()
        canvas.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.POINTER_MOTION_MASK |
                          Gdk.EventMask.LEAVE_NOTIFY_MASK)
        view = Gtk.ScrolledWindow()
        view.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        view.add(canvas)
        box = Gtk.Box(spacing=5)
        label = Gtk.Label(label=page.title, max_width_chars=24, ellipsize=3)
        box.pack_start(label, True, True, 0)
        close = self.button("×", "タブを閉じる", lambda: self.close_tab(tab))
        close.set_relief(Gtk.ReliefStyle.NONE)
        box.pack_end(close, False, False, 0)
        tab = Tab(view, canvas, label, page, [Visit(page)])
        self.tabs[view] = tab
        canvas.connect("draw", self.draw, tab)
        canvas.connect("size-allocate", self.resized, tab)
        canvas.connect("button-press-event", self.click, tab)
        canvas.connect("motion-notify-event", self.hover, tab)
        canvas.connect("leave-notify-event", lambda *_: self.sync(False))
        index = self.notebook.append_page(view, box)
        self.notebook.set_tab_reorderable(view, True)
        view.show_all()
        box.show_all()
        self.notebook.set_current_page(index)
        if url != HOME:
            self.navigate(tab, url)
        else:
            self.sync()
            self.entry.grab_focus()
        return tab

    def close_tab(self, tab):
        if tab.cancel:
            tab.cancel.set()
        if tab.render_source:
            GLib.source_remove(tab.render_source)
        self.notebook.remove_page(self.notebook.page_num(tab.view))
        del self.tabs[tab.view]
        if not self.tabs:
            self.new_tab()

    def sync(self, update_address=True):
        tab = self.current()
        if not tab:
            return False
        url = tab.pending or tab.page.url
        if update_address:
            self.entry.set_text("" if url == HOME else url)
        self.status.set_text("読み込み中…" if tab.pending else tab.page.status)
        self.window.set_title(tab.page.title + " — Hayate Browser")
        self.back.set_sensitive(tab.index > 0)
        self.forward.set_sensitive(tab.index + 1 < len(tab.history))
        self.reload.set_label("×" if tab.pending else "↻")
        self.reload.set_tooltip_text("停止 (Escape)" if tab.pending else "再読み込み (Ctrl+R)")
        return False

    def enter_address(self, field):
        try:
            target = address(field.get_text())
        except ValueError as error:
            self.status.set_text(str(error))
            return
        self.navigate(self.current(), target)

    def refresh(self):
        tab = self.current()
        if tab and tab.pending:
            self.stop(tab)
        elif tab:
            self.navigate(tab, tab.page.url, replace=True)

    def stop(self, tab):
        if tab.cancel:
            tab.cancel.set()
        tab.cancel = None
        tab.pending = ""
        tab.label.set_text(tab.page.title)
        self.sync()

    def step(self, delta):
        tab = self.current()
        if not tab or not 0 <= tab.index + delta < len(tab.history):
            return
        self.stop(tab)
        tab.history[tab.index].scroll = tab.view.get_vadjustment().get_value()
        tab.index += delta
        visit = tab.history[tab.index]
        self.show_page(tab, visit.page, visit.scroll)

    def navigate(self, tab, url, data=None, replace=False):
        if not tab:
            return
        if url != HOME:
            try:
                url = http_url(url)
            except ValueError as error:
                self.status.set_text(str(error))
                return
        if tab.cancel:
            tab.cancel.set()
        token = tab.cancel = Event()
        tab.pending = url
        tab.label.set_text("読み込み中…")
        if tab is self.current():
            self.sync()
        before, _ = urldefrag(tab.page.url)
        after, fragment = urldefrag(url)
        if not replace and data is None and before == after and fragment:
            page = Page(url, tab.page.title, tab.page.tree, tab.page.cascade, tab.page.images, tab.page.status)
            self.finish(tab, token, page, replace)
            return

        future = self.pool.submit(self.loader.load, url, token, data)

        def completed(result):
            try:
                page = result.result()
            except Cancelled:
                return
            except Exception as error:
                print(f"Hayate: {error}", file=sys.stderr)
                page = Page.from_html("<h1>ページを読み込めませんでした</h1>", url, status="読み込みエラー")
            GLib.idle_add(self.finish, tab, token, page, replace)

        future.add_done_callback(completed)

    def finish(self, tab, token, page, replace):
        if tab.view not in self.tabs or tab.cancel is not token:
            return False
        tab.cancel = None
        tab.pending = ""
        scroll = tab.view.get_vadjustment().get_value()
        tab.history[tab.index].scroll = scroll
        if replace:
            tab.history[tab.index] = Visit(page, scroll)
        else:
            del tab.history[tab.index + 1:]
            tab.history.append(Visit(page))
            del tab.history[:-10]
            tab.index = len(tab.history) - 1
        self.show_page(tab, page, scroll if replace else None)
        return False

    def show_page(self, tab, page, scroll):
        tab.page = page
        tab.label.set_text(page.title[:120])
        tab.target_scroll = scroll
        self.schedule_render(tab)
        if tab is self.current():
            self.sync()

    def resized(self, _widget, size, tab):
        if not tab.display or size.width != tab.display.width:
            if tab.display and not tab.render_source:
                tab.target_scroll = tab.view.get_vadjustment().get_value()
            self.schedule_render(tab)

    def schedule_render(self, tab):
        if tab.render_source:
            GLib.source_remove(tab.render_source)
        tab.render_source = GLib.idle_add(self.render, tab)

    def render(self, tab):
        tab.render_source = 0
        width = tab.canvas.get_allocated_width()
        if width <= 1:
            return False
        tab.display = Layout(tab.page, width, tab.zoom).build()
        tab.canvas.set_size_request(-1, max(1, int(tab.display.height * tab.zoom)))
        tab.canvas.queue_draw()
        fragment = unquote(urldefrag(tab.page.url)[1])
        scroll = tab.target_scroll
        if scroll is None:
            scroll = tab.display.anchors.get(fragment, 0) * tab.zoom
        GLib.timeout_add(30, self.scroll_to, tab, tab.display, scroll)
        tab.target_scroll = None
        return False

    def scroll_to(self, tab, display, value):
        if tab.view in self.tabs and tab.display is display:
            tab.view.get_vadjustment().set_value(value)
        return False

    def draw(self, _widget, cr, tab):
        if tab.display:
            cr.scale(tab.zoom, tab.zoom)
            tab.display.draw(cr)
        return False

    def hit(self, tab, event):
        if tab.display:
            return tab.display.hit(event.x / tab.zoom, event.y / tab.zoom)
        return None

    def hover(self, widget, event, tab):
        link = self.hit(tab, event)
        if widget.get_window():
            widget.get_window().set_cursor(
                Gdk.Cursor.new_from_name(widget.get_display(), "pointer") if link else None)
        if link:
            target, _ = link
            self.status.set_text("フォームを開く" if isinstance(target, Element) else target)
        else:
            self.sync(False)
        return False

    def click(self, _widget, event, tab):
        link = self.hit(tab, event)
        if not link or event.button not in {1, 2}:
            return False
        target, new = link
        if isinstance(target, Element):
            self.edit_form(tab, target)
        elif new or event.button == 2 or event.state & Gdk.ModifierType.CONTROL_MASK:
            try:
                self.new_tab(http_url(target))
            except ValueError as error:
                self.status.set_text(str(error))
        else:
            self.navigate(tab, target)
        return True

    def edit_form(self, tab, activated):
        form = form_for(activated)
        if not form:
            return
        popup = Gtk.Dialog(title="フォーム", transient_for=self.window, modal=True)
        popup.add_button("キャンセル", Gtk.ResponseType.CANCEL)
        popup.add_button("送信", Gtk.ResponseType.OK)
        popup.set_default_response(Gtk.ResponseType.OK)
        popup.set_default_size(430, 200)
        scroll = Gtk.ScrolledWindow(max_content_height=480, propagate_natural_height=True)
        grid = Gtk.Grid(column_spacing=12, row_spacing=8, margin=12)
        scroll.add(grid)
        popup.get_content_area().pack_start(scroll, True, True, 0)
        fields, row = [], 0
        for node in form.walk():
            attrs = node.attrs
            name = attrs.get("name")
            kind = attrs.get("type", "text").lower()
            if not name or "disabled" in attrs or node.tag not in {"input", "select", "textarea", "button"}:
                continue
            if node.tag == "button" or kind in {"submit", "button", "reset", "image"}:
                if node is activated and kind in {"text", "submit"}:
                    fields.append((name, lambda value=attrs.get("value", ""): value))
                continue
            if kind == "hidden":
                fields.append((name, lambda value=attrs.get("value", ""): value))
                continue
            if kind in {"file", "radio"} or row >= 64:
                continue
            label = Gtk.Label(label=attrs.get("placeholder") or name, xalign=0, max_width_chars=28, ellipsize=3)
            if node.tag == "select":
                widget = Gtk.ComboBoxText()
                selected = 0
                for option in node.walk():
                    if option.tag == "option" and "disabled" not in option.attrs:
                        if "selected" in option.attrs:
                            selected = len(widget.get_model())
                        widget.append(option.attrs.get("value", option.text()), option.text())
                widget.set_active(selected)
                read = widget.get_active_id
            elif kind == "checkbox":
                widget = Gtk.CheckButton(active="checked" in attrs)
                read = lambda widget=widget, value=attrs.get("value", "on"): value if widget.get_active() else None
            elif node.tag == "textarea":
                widget = Gtk.TextView()
                buffer = widget.get_buffer()
                buffer.set_text(node.text())
                read = lambda buffer=buffer: buffer.get_text(*buffer.get_bounds(), False)
            else:
                widget = Gtk.Entry(hexpand=True, visibility=kind != "password", activates_default=True)
                widget.set_text(attrs.get("value", ""))
                read = widget.get_text
            grid.attach(label, 0, row, 1, 1)
            grid.attach(widget, 1, row, 1, 1)
            fields.append((name, read))
            row += 1
        popup.show_all()
        response = popup.run()
        values = [(name, value) for name, read in fields if (value := read()) is not None]
        popup.destroy()
        if response == Gtk.ResponseType.OK:
            try:
                target, data = request_for(tab.page.url, form, values)
                self.navigate(tab, target, data)
            except ValueError as error:
                self.status.set_text(str(error))

    def keypress(self, _widget, event):
        key = Gdk.keyval_name(event.keyval)
        if event.state & Gdk.ModifierType.CONTROL_MASK:
            tab = self.current()
            if key in {"l", "L"}:
                self.entry.grab_focus()
                self.entry.select_region(0, -1)
            elif key in {"t", "T"}:
                self.new_tab()
            elif key in {"w", "W"} and tab:
                self.close_tab(tab)
            elif key in {"r", "R"}:
                self.refresh()
            elif key in {"plus", "equal", "minus", "0"} and tab:
                old = tab.zoom
                tab.zoom = 1 if key == "0" else min(2, max(0.5, old + (-0.1 if key == "minus" else 0.1)))
                tab.target_scroll = tab.view.get_vadjustment().get_value() * tab.zoom / old
                self.schedule_render(tab)
            else:
                return False
            return True
        if event.state & Gdk.ModifierType.MOD1_MASK and key in {"Left", "Right"}:
            self.step(-1 if key == "Left" else 1)
            return True
        if key == "Escape" and self.current() and self.current().pending:
            self.stop(self.current())
            return True
        if key == "F5":
            self.refresh()
            return True
        return False


def launch(urls):
    if not Gtk.init_check()[0]:
        print("Hayate: Wayland または X11 のディスプレイに接続できません。", file=sys.stderr)
        return 1
    return Browser(urls).run([sys.argv[0]])
