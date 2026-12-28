#!/bin/bash
set -eu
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
for n in $(seq 1 100); do
    if call_player "$prop.Get" "$player" PlaybackStatus 2>/dev/null | grep -q Playing; then break; fi
    sleep 0.05
done
call_player "$player.Pause"
sleep 0.1
call_player "$prop.Get" "$player" PlaybackStatus | grep Paused
call_player "$prop.Get" "$player" Metadata | grep 'Bear Player'
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/0 12000000
sleep 0.1
call_player "$prop.Get" "$player" Position | grep 12000000
call_player "$prop.Set" "$player" Volume '<0.25>'
sleep 0.1
call_player "$prop.Get" "$player" Volume | grep 0.25
gdbus call --session --dest org.mpris.MediaPlayer2.bearplayer --object-path /StatusNotifierItem --method org.kde.StatusNotifierItem.SecondaryActivate 0 0
sleep 0.1
call_player "$prop.Get" "$player" PlaybackStatus | grep Playing
# Verify command routing on the same stereo/visual cue used on real devices.
wait_track(){
    for n in $(seq 1 100); do
        if call_player "$prop.Get" "$player" Metadata | grep -q "/track/$1'"; then return 0; fi
        sleep 0.05
    done
    echo "Expected track $1" >&2
    return 1
}
call_player "$player.Next"
wait_track 1
call_player "$player.Pause"
sleep 0.1
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/1 21000000
sleep 0.1
call_player "$prop.Get" "$player" Position | grep 21000000
# The first item is no longer current. Out-of-range positions on
# the current item must also leave the paused timeline unchanged.
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/0 1000000
call_player "$player.SetPosition" /org/mpris/MediaPlayer2/track/1 31000000
sleep 0.1
call_player "$prop.Get" "$player" Position | grep 21000000
call_player "$player.Play"
sleep 0.1
call_player "$prop.Get" "$player" PlaybackStatus | grep Playing
call_player "$player.Previous"
wait_track 0
call_player org.mpris.MediaPlayer2.Quit
wait "$pid"
trap 'rm -rf "$work"' EXIT
