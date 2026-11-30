#!/usr/bin/env python3
"""A stand-in tray app for the test rig: one StatusNotifierItem (an icon name, no menu) on the
session bus it is started on (rig.sh bus python3 fake-tray.py [ICON-NAME]), registered with
kestrel's watcher. A click (Activate) does nothing but answer."""

import sys

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

XML = """
<node>
  <interface name="org.kde.StatusNotifierItem">
    <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Category" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
  </interface>
</node>
"""

ICON = sys.argv[1] if len(sys.argv) > 1 else "utilities-terminal"
PROPS = {
    "Id": GLib.Variant("s", "rig-tray"),
    "Title": GLib.Variant("s", "Rig Tray"),
    "Category": GLib.Variant("s", "ApplicationStatus"),
    "Status": GLib.Variant("s", "Active"),
    "IconName": GLib.Variant("s", ICON),
    "ItemIsMenu": GLib.Variant("b", False),
}


def on_call(_c, _sender, _path, _iface, _method, _params, inv):
    inv.return_value(None)


def on_get(_c, _sender, _path, _iface, prop):
    return PROPS.get(prop)


def on_bus(c, name):
    info = Gio.DBusNodeInfo.new_for_xml(XML)
    c.register_object("/StatusNotifierItem", info.interfaces[0], on_call, on_get, None)
    c.call_sync(
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
        "RegisterStatusNotifierItem",
        GLib.Variant("(s)", (name,)),
        None,
        Gio.DBusCallFlags.NONE,
        -1,
        None,
    )


Gio.bus_own_name(
    Gio.BusType.SESSION,
    "org.kde.StatusNotifierItem-rig-1",
    Gio.BusNameOwnerFlags.NONE,
    on_bus,
    None,
    None,
)
GLib.MainLoop().run()
