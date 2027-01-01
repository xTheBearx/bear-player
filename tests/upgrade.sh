#!/bin/bash
# Install, upgrade, play through D-Bus and purge both native Debian packages.
set -euo pipefail
[[ ${RUNNER_ENVIRONMENT:-} == github-hosted && $# == 4 ]]
old=$1 new=$2 previous=$3 version=$4
arch=$(dpkg --print-architecture)
bin=/usr/bin/bear-player
desktop=/usr/share/applications/bear-player.desktop
profile=${XDG_CONFIG_HOME:-$HOME/.config}/bear-player
[[ ! -e $profile && ! -e $bin && ! -e $desktop ]]

install_player() {
    local version=${2/-rc./~rc.}
    sudo apt-get install --no-install-recommends --yes "$1"
    [[ $(dpkg-query -W -f='${Version}' bear-player) == "$version" ]]
    [[ $(dpkg-query -W -f='${Architecture}' bear-player) == "$arch" ]]
    [[ -x $bin && -f $desktop ]]
    grep -Fx 'Exec=bear-player %F' "$desktop"
}
remove_player() {
    sudo apt-get purge --yes bear-player
    [[ ! -e $bin && ! -e $desktop ]]
}
play_sample() {
    dbus-run-session -- bash tests/mpris.sh "$bin"
}

sudo apt-get update
sudo apt-get install -y dbus python3-gi
install_player "$new" "$version"
play_sample
remove_player
install_player "$old" "$previous"
mkdir -p "$profile"
printf 'look=Light\nrecent=on\nskip=off\ncard=off\n' > "$profile/settings.txt"
printf '{"hidden":[],"keys":[]}\n' > "$profile/preferences.json"
printf '12\t/home/bear/play.mp4\n' > "$profile/history.txt"
printf '#EXTM3U\n/home/bear/play.mp4\n' > "$profile/queue.m3u8"
list=$(mktemp)
trap 'rm -f "$list"' EXIT
sha256sum "$profile"/{settings.txt,preferences.json,history.txt,queue.m3u8} \
    > "$list"
install_player "$new" "$version"
sha256sum --check "$list"
play_sample
remove_player
sha256sum --check "$list"
