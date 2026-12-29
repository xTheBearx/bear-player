#!/bin/bash
set -euo pipefail
export SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy G_DEBUG=fatal-criticals
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
PYTHONPATH=tests python3 - "$work/hidden.y4m" <<'PY'
import sys
from desktop_check import fixture, Path
fixture(Path(sys.argv[1]).with_name('cue.avi'))
open(sys.argv[1],"wb").write(b"YUV4MPEG2 W16 H16 F10:1 C420\n"+(b"FRAME\n"+bytes([128])*384)*500)
PY
target/debug/bear-player --private "$work/hidden.y4m" "$work/cue.avi" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$work"' EXIT
call_player(){
    gdbus call --session --dest org.mpris.MediaPlayer2.bearplayer --object-path /org/mpris/MediaPlayer2 --method "$@" --timeout 5
}
prop=org.freedesktop.DBus.Properties
player=org.mpris.MediaPlayer2.Player
wait_property(){
    local value=""
    for n in $(seq 1 100); do
        if value=$(call_player "$prop.Get" "$player" "$1" 2>/dev/null) && [[ "$value" == *"$2"* ]]; then
            echo "$value"
            return 0
        fi
        sleep 0.05
    done
    echo "Expected $1 to contain $2, got $value" >&2
    return 1
}
wait_property PlaybackStatus Playing
call_player "$player.Pause"
wait_property PlaybackStatus Paused
wait_property Metadata 'Bear Player'
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/0 12000000
wait_property Position 12000000
call_player "$prop.Set" "$player" Volume '<0.25>'
wait_property Volume 0.25
gdbus call --session --dest org.mpris.MediaPlayer2.bearplayer --object-path /StatusNotifierItem --method org.kde.StatusNotifierItem.SecondaryActivate 0 0
gdbus call --session --dest org.mpris.MediaPlayer2.bearplayer --object-path /StatusNotifierItem --method "$prop.Get" org.kde.StatusNotifierItem IconPixmap | grep -q '(32, 32, \[byte 0x00'
wait_property PlaybackStatus Playing
# Verify command routing on the same stereo/visual cue used on real devices.
call_player "$player.Next"
wait_property Metadata "/track/1'"
call_player "$player.Pause"
wait_property PlaybackStatus Paused
# The module belongs to the Python of the system, which can be an older or newer
# one than python3.
tray=""
for python in /usr/bin/python3 /usr/bin/python3.??; do
    if [[ -z "$tray" ]] && "$python" -c 'from gi.repository import Gio' 2>/dev/null; then
        tray=$python
    fi
done
if [[ -n "$tray" ]]; then
    "$tray" tests/tray_host.py
else
    echo "Tray host replacement test skipped (install python3-gi)" >&2
fi
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/1 21000000
wait_property Position 21000000
# The first item is no longer current. Out-of-range positions on
# the current item must also leave the paused timeline unchanged.
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/0 1000000
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/1 31000000
sleep 0.1
call_player "$prop.Get" "$player" Position | grep 21000000
call_player "$player.Play"
wait_property PlaybackStatus Playing
call_player "$player.Stop"
wait_property PlaybackStatus Stopped
wait_property Position 'int64 0>'
call_player "$player.Play"
wait_property PlaybackStatus Playing
call_player "$player.Previous"
wait_property Metadata "/track/0'"
call_player "$player.Stop"
call_player "$player.Stop"
wait_property PlaybackStatus Stopped
wait_property Position 'int64 0>'
wait_property CanPlay true
call_player "$player.Play"
wait_property PlaybackStatus Playing
call_player org.mpris.MediaPlayer2.Quit
wait "$pid"
trap 'rm -rf "$work"' EXIT
