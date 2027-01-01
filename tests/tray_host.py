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


def _call(conn, endpoint, method, arguments):
    return conn.call_sync(
        *endpoint, method, arguments, None, Gio.DBusCallFlags.NONE, 3000, None
    ).unpack()


def _request_name(conn):
    def dbus(method, signature, *args):
        endpoint = (BUS, "/org/freedesktop/DBus", BUS)
        return _call(conn, endpoint, method, GLib.Variant(signature, args))[0]

    sender = dbus("GetNameOwner", "(s)", NAME)
    if dbus("RequestName", "(su)", WATCHER, 4) != 1:
        raise RuntimeError(
            "expected a private bus with no existing tray host"
        )
    return sender


def _check_metadata(props):
    if (props["Id"], props["Status"], props["Title"]) != (
        "bear-player",
        "Active",
        "Bear Player",
    ):
        raise ValueError(f"unexpected tray metadata {props}")
    _check_icons(props)


def _check_icons(props):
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


def _exercise_item(conn, sender):
    def item(method, signature, *args):
        endpoint = (sender, "/StatusNotifierItem", ITEM)
        return _call(conn, endpoint, method, GLib.Variant(signature, args))

    def get(key):
        endpoint = (sender, PATH, PROPERTIES)
        args = GLib.Variant("(ss)", (PLAYER, key))
        return _call(conn, endpoint, "Get", args)[0]

    service = (sender, "/StatusNotifierItem", PROPERTIES)
    args = GLib.Variant("(s)", (ITEM,))
    _check_metadata(_call(conn, service, "GetAll", args)[0])
    item("Activate", "(ii)", 0, 0)
    item("Activate", "(ii)", 0, 0)
    for status in ("Playing", "Paused"):
        item("SecondaryActivate", "(ii)", 0, 0)
        wait_until(lambda: get("PlaybackStatus") == status)
    for delta, value in [(120, 0.30), (-120, 0.25)]:
        item("Scroll", "(is)", delta, "vertical")
        wait_until(lambda: abs(get("Volume") - value) < 1e-5)


def _register(conn, calls):
    def register(bus, sender, *message):
        _, _, method, args, reply = message
        calls.append((sender, method, args.unpack()))
        reply.return_value(None)

    return conn.register_object(
        "/StatusNotifierWatcher", INFO.interfaces[0], register, None, None
    )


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
    reg = _register(conn, calls)
    try:
        sender = _request_name(conn)
        wait_until(lambda: calls)
        expected = [
            (sender, "RegisterStatusNotifierItem", ("/StatusNotifierItem",))
        ]
        if calls != expected:
            raise ValueError(f"unexpected tray registration {calls}")

        _exercise_item(conn, sender)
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
