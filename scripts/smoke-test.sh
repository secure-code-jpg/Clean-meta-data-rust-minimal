#!/bin/sh
# Run under dbus-run-session on an isolated GitHub runner with no real display.
set -eu
id=io.github.secure_code_jpg.plain-clean
flatpak install --user --noninteractive -y --bundle dist/plain-clean.flatpak
flatpak info --user --show-permissions "$id" | tee dist/permissions.txt
grep -Eq '^sockets=wayland;?$' dist/permissions.txt
if grep -Eq '^(shared|devices|filesystems|features)=.+' dist/permissions.txt; then exit 1; fi
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
unset DISPLAY WAYLAND_DISPLAY
cat > target/sway.conf <<'CONFIG'
output * resolution 1000x680
default_border none
focus_follows_mouse no
CONFIG
sway -c "$PWD/target/sway.conf" > target/sway.log 2>&1 &
compositor=$!
trap 'kill "$compositor" 2>/dev/null || true' EXIT
for _ in $(seq 1 30); do
    test ! -S "$XDG_RUNTIME_DIR/wayland-1" || break
    test ! -S "$XDG_RUNTIME_DIR/wayland-0" || break
    sleep 0.2
done
cat target/sway.log
socket=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' | head -n 1)
test -n "$socket"
WAYLAND_DISPLAY=$(basename "$socket")
export WAYLAND_DISPLAY
flatpak run --user "$id" &
app=$!
sleep 6
kill -0 "$app"
grim dist/plain-clean.png
# Measure the idle GUI only. The compositor and packaging tools are separate processes.
python3 scripts/idle.py | tee dist/idle.txt
kill "$app"
