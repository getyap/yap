#!/usr/bin/python3
"""Stands in for the desktop's RemoteDesktop portal under Xvfb, where no desktop provides one.

    portal_double.py READY_FILE

Yap talks to it over D-Bus exactly as it does to a real portal. The keys it asks for are pressed with
AT-SPI2, whose registry uses XTest, so the focused app receives them from the X server. Permission is
always granted, unless the file READY_FILE + ".deny" exists.
"""
import os
import sys

import gi

gi.require_version("Atspi", "2.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Atspi, Gdk, Gio, GLib  # noqa: E402

PATH = "/org/freedesktop/portal/desktop"
XML = """<node><interface name="org.freedesktop.portal.RemoteDesktop">
  <method name="CreateSession"><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="SelectDevices"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="Start"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="a{sv}" direction="in"/><arg type="o" direction="out"/></method>
  <method name="NotifyKeyboardKeysym"><arg type="o" direction="in"/><arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="in"/></method>
  <property name="AvailableDeviceTypes" type="u" access="read"/>
  <property name="version" type="u" access="read"/>
</interface></node>"""
SESSION_XML = """<node><interface name="org.freedesktop.portal.Session">
  <method name="Close"/><property name="version" type="u" access="read"/>
</interface></node>"""


class Portal:
    def __init__(self, ready):
        self.ready = ready
        self.keymap = Gdk.Keymap.get_for_display(Gdk.Display.get_default())
        self.interface = Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0]
        self.session = Gio.DBusNodeInfo.new_for_xml(SESSION_XML).interfaces[0]
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        self.bus.register_object(PATH, self.interface, self.call, self.get, None)
        Gio.bus_own_name_on_connection(self.bus, "org.freedesktop.portal.Desktop",
                                       Gio.BusNameOwnerFlags.NONE, self.owned, None)

    def owned(self, *_):
        open(self.ready, "w").close()

    def get(self, _bus, _sender, _path, _interface, name):
        return GLib.Variant("u", 1 if name == "AvailableDeviceTypes" else 2)

    def respond(self, sender, options, invocation, code, results):
        """Answers with a request object that then reports the result, as portals do."""
        caller = sender[1:].replace(".", "_")
        request = f"{PATH}/request/{caller}/{options.get('handle_token', 'yap')}"
        invocation.return_value(GLib.Variant("(o)", (request,)))
        self.bus.emit_signal(sender, request, "org.freedesktop.portal.Request", "Response",
                             GLib.Variant("(ua{sv})", (code, results)))

    def call(self, _bus, sender, _path, _interface, method, parameters, invocation):
        args = parameters.unpack()
        if method == "CreateSession":
            token = args[0].get("session_handle_token", "yap")
            session = f"{PATH}/session/{sender[1:].replace('.', '_')}/{token}"
            registered = []

            def close(_bus, _sender, _path, _interface, _method, _parameters, request):
                request.return_value(None)
                self.bus.unregister_object(registered[0])

            registered.append(self.bus.register_object(
                session, self.session, close, lambda *_: GLib.Variant("u", 1), None))
            self.respond(sender, args[0], invocation, 0, {"session_handle": GLib.Variant("s", session)})
        elif method == "SelectDevices":
            self.respond(sender, args[1], invocation, 0, {})
        elif method == "Start":
            denied = os.path.exists(self.ready + ".deny")
            self.respond(sender, args[2], invocation, 1 if denied else 0,
                         {} if denied else {"devices": GLib.Variant("u", 1)})
        elif method == "NotifyKeyboardKeysym":
            self.press(args[2], args[3] == 1)
            invocation.return_value(None)

    def press(self, keysym, down):
        found, keys = self.keymap.get_entries_for_keyval(keysym)
        if found:
            kind = Atspi.KeySynthType.PRESS if down else Atspi.KeySynthType.RELEASE
            Atspi.generate_keyboard_event(keys[0].keycode, None, kind)


if __name__ == "__main__":
    Atspi.init()
    Portal(sys.argv[1])
    GLib.MainLoop().run()
