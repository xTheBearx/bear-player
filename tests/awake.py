"""Identify the bus client keeping the computer awake during mpris.sh."""
import os
import subprocess
import sys
import tempfile
import time
import wave

from gi.repository import Gio, GLib

BUS = "org.freedesktop.DBus"
PLAYER = "org.mpris.MediaPlayer2.Player"
KDE = (
    "org.freedesktop.PowerManagement",
    "/org/freedesktop/PowerManagement/Inhibit",
    "org.freedesktop.PowerManagement.Inhibit",
    "ss",
)
GNOME = ("org.gnome.SessionManager", "/org/gnome/SessionManager",
         "org.gnome.SessionManager", "susu")


def spin(check, timeout=8):
    end = time.monotonic() + timeout
    while not check():
        assert time.monotonic() < end, "nothing happened"
        while GLib.MainContext.default().iteration(False):
            pass
        time.sleep(0.02)


DBUS = (BUS, "/org/freedesktop/DBus", BUS)
MPRIS = ("org.mpris.MediaPlayer2.bearplayer", "/org/mpris/MediaPlayer2", PLAYER)


def _call(bus, endpoint, method, args):
    return bus.call_sync(*endpoint, method, args, None, 0, 3000, None)


def _watch(bus, service):
    name, path, interface, kinds = service
    asked, gone = [], []
    inputs = "".join(f'<arg type="{k}" direction="in"/>' for k in kinds)
    info = Gio.DBusNodeInfo.new_for_xml(
        f'<node><interface name="{interface}"><method name="Inhibit">{inputs}'
        '<arg type="u" direction="out"/></method></interface></node>')

    def inhibit(_, sender, *rest):
        asked.append((sender, rest[3].unpack()))
        rest[4].return_value(GLib.Variant("(u)", (7,)))

    def owner(*args):
        name, _, new = args[5].unpack()
        if not new:
            gone.append(name)

    bus.register_object(path, info.interfaces[0], inhibit, None, None)
    bus.signal_subscribe(BUS, BUS, "NameOwnerChanged", None, None, 0, owner)
    _call(bus, DBUS, "RequestName", GLib.Variant("(su)", (name, 4)))
    return asked, gone


def _check_inhibitor(bus, asked, gone):
    def order(method):
        _call(bus, MPRIS, method, None)

    spin(lambda: asked)
    sender, body = asked[0]
    assert body in [
        ("Bear Player", "Playing"),
        ("Bear Player", 0, "Playing", 4),
    ], body
    order("Pause")
    spin(lambda: sender in gone)
    order("Play")
    spin(lambda: len(asked) == 2)
    # A film keeps the screen on instead, which SDL sees to.
    order("Next")
    spin(lambda: asked[1][0] in gone)
    assert len(asked) == 2


def check(player, song, film, service):
    flags = Gio.DBusConnectionFlags
    bus = Gio.DBusConnection.new_for_address_sync(
        os.environ["DBUS_SESSION_BUS_ADDRESS"],
        flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION, None, None)
    asked, gone = _watch(bus, service)
    run = subprocess.Popen([player, "--private", song, film])
    try:
        _check_inhibitor(bus, asked, gone)
    finally:
        run.kill()
        run.wait()
        bus.close_sync(None)


def main():
    player = os.path.abspath(sys.argv[1])
    with tempfile.TemporaryDirectory() as folder:
        song, film = folder + "/song.wav", folder + "/film.y4m"
        with wave.open(song, "wb") as f:
            f.setparams((1, 2, 8000, 0, "NONE", ""))
            f.writeframes(bytes(16000 * 60))
        with open(film, "wb") as f:
            f.write(
                b"YUV4MPEG2 W16 H16 F10:1 C420\n"
                + (b"FRAME\n" + bytes(384)) * 500
            )
        for service in (KDE, GNOME):
            check(player, song, film, service)
    print("The computer stays awake for music only while it plays")


if __name__ == "__main__":
    main()
