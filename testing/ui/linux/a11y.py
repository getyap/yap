"""Finds and operates controls of running apps through AT-SPI2, as a screen reader does."""
from __future__ import annotations

import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib  # noqa: E402

from driver import Failure, Keys, Yap  # noqa: E402
from session import Desktop, wait_for  # noqa: E402

State = Atspi.StateType


class Node:
    """An accessible object. Anything that went away meanwhile counts as not matching.

    The library caches what it reads, and would keep states from the middle of an animation. So the
    cache is cleared before looking. Don't switch it off with `set_cache_mask` instead: the library
    then deadlocks now and then, when an event arrives while it waits for an answer."""

    def __init__(self, accessible: Atspi.Accessible) -> None:
        self.raw = accessible

    @property
    def name(self) -> str:
        return self.raw.get_name() or ""

    @property
    def role(self) -> str:
        return self.raw.get_role_name()

    def has(self, state: State) -> bool:
        self.raw.clear_cache_single()
        return self.raw.get_state_set().contains(state)

    def children(self) -> list["Node"]:
        found = [self.raw.get_child_at_index(i) for i in range(self.raw.get_child_count())]
        return [Node(child) for child in found if child]

    def walk(self):
        yield self
        try:
            children = self.children()
        except GLib.Error:
            return
        for child in children:
            yield from child.walk()

    def find_all(self, role: str | None = None, name=None, showing: bool | None = True) -> list["Node"]:
        """`name` is the exact name, or a function of it."""
        found = []
        self.raw.clear_cache()
        for node in self.walk():
            try:
                if (role is None or node.role == role) \
                        and (name is None or (name(node.name) if callable(name) else node.name == name)) \
                        and (showing is None
                             or node.raw.get_state_set().contains(State.SHOWING) == showing):
                    found.append(node)
            except GLib.Error:
                continue
        return found

    def find(self, role: str | None = None, name=None, showing: bool | None = True,
             timeout: float = 5) -> "Node":
        found = wait_for(lambda: self.find_all(role, name, showing), timeout, 0.05)
        if not found:
            names = sorted({f"{n.role} {n.name!r}" for n in self.find_all(role) if n.name})[:25]
            raise Failure(f"no {role or 'object'} {name if isinstance(name, str) else ''!r} on screen; "
                          f"there are {names}")
        return found[0]

    def act(self, action: str = "Press") -> None:
        interface = self.raw.get_action_iface()
        for i in range(interface.get_n_actions() if interface else 0):
            if interface.get_action_name(i) == action:
                if not interface.do_action(i):
                    raise Failure(f"{self.role} {self.name!r} refused to {action}")
                return
        raise Failure(f"{self.role} {self.name!r} has no action {action}")

    def text(self) -> str:
        interface = self.raw.get_text_iface()
        return Atspi.Text.get_text(interface, 0, -1) if interface else ""

    def extents(self) -> tuple[int, int, int, int]:
        box = self.raw.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        return box.x, box.y, box.width, box.height


def apps() -> list[Node]:
    # Without this, the library keeps showing what it saw first.
    desktop = Atspi.get_desktop(0)
    desktop.clear_cache()
    return Node(desktop).children()


def app(name: str, timeout: float = 10, pid: int | None = None) -> Node:
    def found():
        try:
            return [a for a in apps() if a.name == name and pid in (None, a.raw.get_process_id())]
        except GLib.Error:
            return []

    matches = wait_for(found, timeout, 0.05)
    if not matches:
        raise Failure(f"{name} is not in the AT-SPI2 tree, only {[a.name for a in apps()]}")
    return matches[0]


class Typist:
    """Types with a keyboard: KWin's through the portal, or the X server's through AT-SPI2."""

    def __init__(self, desktop: Desktop) -> None:
        self.keys = Keys() if desktop.is_kwin else None

    def type(self, text: str) -> None:
        for char in text:
            if self.keys:
                self.keys.tap(ord(char))
            else:
                Atspi.generate_keyboard_event(ord(char), None, Atspi.KeySynthType.SYM)
            time.sleep(0.02)


class YapWindow:
    """Yap's window, seen through AT-SPI2."""

    TABS = {"history": "History", "models": "Models", "settings": "Settings", "about": "About"}

    def __init__(self, yap: Yap, tab: str = "history") -> None:
        self.yap = yap
        self.opened = yap.open_window(tab)
        self.app = app("yap", pid=yap.window_pid())
        self.frame = self.app.find("frame", "Yap")

    def __enter__(self) -> "YapWindow":
        return self

    def __exit__(self, kind, *_) -> None:
        if kind is None:
            self.yap.close_window()

    def show(self, tab: str) -> Node:
        """Clicks a tab in the sidebar and returns its page."""
        title = self.TABS[tab]
        item = self.frame.find("list item", title)
        if not item.has(State.CHECKED):
            item.act()
        return self.page(title)

    def page(self, title: str) -> Node:
        return self.frame.find("panel", title)

    def rows(self) -> list[str]:
        """The transcripts that History shows, from top to bottom."""
        rows = self.page("History").find_all("list item")
        return [" ".join(label.name for label in row.find_all("label")[1:]) for row in rows]

    def row(self, transcript: str) -> Node:
        def found():
            rows = self.page("History").find_all("list item")
            return [row for row in rows if row.find_all("label", transcript)]

        rows = wait_for(found, 5, 0.05)
        if not rows:
            raise Failure(f"{transcript!r} is not in History, only {self.rows()}")
        return rows[0]

    def menu(self, transcript: str, item: str) -> None:
        """Picks `item` from the "…" menu of a transcript."""
        self.row(transcript).find("button", "More").act()
        self.app.find("menu item", item).act()

    def search(self, typist: Typist, query: str) -> Node:
        field = self.page("History").find("text", "Search")
        field.act("Set Focus")
        if not wait_for(lambda: field.has(State.FOCUSED), 3):
            raise Failure("the search field didn't take the focus")
        typist.type(query)
        if not wait_for(lambda: field.text() == query, 3):
            raise Failure(f"typed {query!r}, but the search field has {field.text()!r}")
        return field
