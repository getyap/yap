#!/usr/bin/python3
"""A small, accessible text editor that Yap pastes into.

    target_editor.py [--text TEXT] [--file FILE] [--title TITLE]

A GTK 3 text view, which has the AT-SPI2 Text and EditableText interfaces. Prints a JSON line with a
CLOCK_MONOTONIC timestamp for every change and focus change, and keeps FILE equal to the text. Reads
commands from stdin, one JSON object per line: {"text": ...} replaces the text and puts the caret at
its end, {"focus": true} asks for the keyboard, {"hide": true} gives it up, {"quit": true} quits.
"""
import argparse
import json
import os
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402


class Editor:
    def __init__(self, args):
        self.file = args.file
        self.window = Gtk.Window(title=args.title, default_width=480, default_height=240)
        self.view = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR)
        self.view.get_accessible().set_name("Target text")
        self.buffer = self.view.get_buffer()
        # Takes the focus for a moment, so that focusing the text is always news to other programs.
        self.other = Gtk.Button(label="Other field")
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.pack_start(self.view, True, True, 0)
        box.pack_start(self.other, False, False, 0)
        self.window.add(box)
        self.window.connect("destroy", Gtk.main_quit)
        self.buffer.connect("changed", self.changed)
        self.view.connect("notify::has-focus", self.report_focus)
        self.window.connect("notify::is-active", self.report_focus)
        self.replace(args.text)
        self.window.show_all()
        self.focus()
        GLib.io_add_watch(sys.stdin.fileno(), GLib.PRIORITY_DEFAULT,
                          GLib.IO_IN | GLib.IO_HUP, self.command)

    def text(self):
        return self.buffer.get_text(*self.buffer.get_bounds(), True)

    def say(self, event, **data):
        print(json.dumps({"event": event, "mono_ns": time.monotonic_ns(), **data}), flush=True)

    def changed(self, _buffer):
        text = self.text()
        self.say("changed", text=text)
        if self.file:
            with open(self.file + ".tmp", "w", encoding="utf-8") as file:
                file.write(text)
            os.replace(self.file + ".tmp", self.file)

    def report_focus(self, *_):
        self.say("focus", focused=self.view.has_focus() and self.window.is_active())

    def replace(self, text):
        # One change instead of a deletion and an insertion.
        self.buffer.handler_block_by_func(self.changed)
        self.buffer.set_text(text)
        self.buffer.place_cursor(self.buffer.get_end_iter())
        self.buffer.handler_unblock_by_func(self.changed)
        self.changed(self.buffer)

    def focus(self):
        self.window.show()
        self.other.grab_focus()
        self.view.grab_focus()
        self.window.present()
        if self.window.get_window():
            # Works without a window manager as well.
            self.window.get_window().focus(0)

    def command(self, _fd, condition):
        line = sys.stdin.readline() if condition & GLib.IO_IN else ""
        if not line:
            Gtk.main_quit()
            return False
        request = json.loads(line)
        if "text" in request:
            self.replace(request["text"])
        if request.get("focus"):
            self.focus()
            self.report_focus()
        if request.get("hide"):
            self.window.hide()
        if request.get("quit"):
            Gtk.main_quit()
        return True


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--text", default="")
    parser.add_argument("--file")
    parser.add_argument("--title", default="Yap target editor")
    Editor(parser.parse_args())
    Gtk.main()


if __name__ == "__main__":
    main()
