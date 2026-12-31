"""Act as two consecutive Linux tray hosts on the private bus in mpris.sh."""

import os
import time

from gi.repository import Gio, GLib

WATCHER = "org.kde.StatusNotifierWatcher"
ITEM = "org.kde.StatusNotifierItem"
ROOT = "org.mpris.MediaPlayer2"
NAME = ROOT + ".bearplayer"
PLAYER = ROOT + ".Player"
PATH = "/org/mpris/MediaPlayer2"
PROPERTIES = "org.freedesktop.DBus.Properties"
BUS = "org.freedesktop.DBus"
INFO = Gio.DBusNodeInfo.new_for_xml(f"""<node>
  <interface name="{WATCHER}">
    <method name="RegisterStatusNotifierItem">
      <arg type="s" direction="in"/>
    </method>
  </interface>
</node>""")


def wait_until(check, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        while GLib.MainContext.default().iteration(False):
            pass
        if check():
            return
        time.sleep(0.02)
    raise TimeoutError("tray or player did not reach expected state")


def session():
    # A separate connection per host gives the replacement a new unique owner.
    flags = Gio.DBusConnectionFlags
    conn = Gio.DBusConnection.new_for_address_sync(
        os.environ["DBUS_SESSION_BUS_ADDRESS"],
        flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION,
        None,
        None,
    )
    calls = []

    def register(bus, sender, path, interface, method, args, reply):
        calls.append((sender, method, args.unpack()))
        reply.return_value(None)

    reg = conn.register_object(
        "/StatusNotifierWatcher", INFO.interfaces[0], register, None, None
    )

    def call(dest, path, interface, method, signature="()", *args):
        return conn.call_sync(
            dest,
            path,
            interface,
            method,
            GLib.Variant(signature, args),
            None,
            Gio.DBusCallFlags.NONE,
            3000,
            None,
        ).unpack()

    def dbus(method, signature, *args):
        return call(
            BUS, "/org/freedesktop/DBus", BUS, method, signature, *args
        )[0]

    try:
        sender = dbus("GetNameOwner", "(s)", NAME)
        if dbus("RequestName", "(su)", WATCHER, 4) != 1:
            raise RuntimeError(
                "expected a private bus with no existing tray host"
            )
        wait_until(lambda: calls)
        expected = [
            (sender, "RegisterStatusNotifierItem", ("/StatusNotifierItem",))
        ]
        if calls != expected:
            raise ValueError(f"unexpected tray registration {calls}")

        def item(method, signature, *args):
            return call(
                sender, "/StatusNotifierItem", ITEM, method, signature, *args
            )

        def get(key):
            return call(sender, PATH, PROPERTIES, "Get", "(ss)", PLAYER, key)[0]

        props = call(
            sender, "/StatusNotifierItem", PROPERTIES, "GetAll", "(s)", ITEM
        )[0]
        if (props["Id"], props["Status"], props["Title"]) != (
            "bear-player",
            "Active",
            "Bear Player",
        ):
            raise ValueError(f"unexpected tray metadata {props}")
        # Without a name, a tray shows the pictures.
        sizes = [(w, h, len(data)) for w, h, data in props["IconPixmap"]]
        if props["IconName"] or sizes != [(n, n, 4 * n * n) for n in (32, 64)]:
            raise ValueError(
                f"unexpected tray icon {props['IconName']!r} {sizes}"
            )
        for n, _, data in props["IconPixmap"]:
            # Only the round corners are transparent.
            solid = [v == 255 for v in data[::4]]
            corners = [solid[0], solid[n - 1], solid[-n], solid[-1]]
            if len(set(data)) < 10 or any(corners) or sum(solid) < 0.9 * n * n:
                raise ValueError("empty or transparent tray icon")
        item("Activate", "(ii)", 0, 0)
        item("Activate", "(ii)", 0, 0)
        for status in ("Playing", "Paused"):
            item("SecondaryActivate", "(ii)", 0, 0)
            wait_until(lambda: get("PlaybackStatus") == status)
        for delta, value in [(120, 0.30), (-120, 0.25)]:
            item("Scroll", "(is)", delta, "vertical")
            wait_until(lambda: abs(get("Volume") - value) < 1e-5)
        if calls != expected:
            raise ValueError(f"duplicate registrations {calls}")
        return conn.get_unique_name(), sender
    finally:
        conn.unregister_object(reg)
        conn.close_sync(None)


if __name__ == "__main__":
    first, original = session()
    second, current = session()
    if first == second or original != current:
        raise ValueError("expected a new tray host and the same player")
    print("Tray registration, replacement, metadata, play/pause and volume OK")
