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
xwayland disable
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
# Exercise the installed launcher as a file manager would. The input files are
# outside the sandbox, so the Documents portal has to forward them to the app.
desktop="$HOME/.local/share/flatpak/exports/share/applications/$id.desktop"
grep -E '^Exec=.*--file-forwarding .*@@ %F @@' "$desktop"
grep -q '^MimeType=.*image/jpeg;' "$desktop"
first="$PWD/target/Beach #1.pgm"
second="$PWD/target/Forest 2.pgm"
printf 'P5\n#Sample camera\n1 1\n255\nX' > "$first"
printf 'P5\n#Second camera\n1 1\n255\nY' > "$second"
sha256sum "$first" "$second" > target/originals.sha256
G_MESSAGES_DEBUG=flatpak gio launch "$desktop" "$first" "$second"
sleep 7
flatpak ps --columns=application | grep -F "$id"
grim dist/plain-clean.png
# A running window alone can also mean the portal paths were inaccessible.
# Check both rows and the automatically displayed metadata on the runner.
grim -s 3 target/preview.png
tesseract target/preview.png target/preview --psm 11
cat target/preview.txt
if ! grep -iq 'Beach' target/preview.txt ||
   ! grep -iq 'Forest' target/preview.txt ||
   ! grep -iq 'Sample camera' target/preview.txt; then
    # Diagnose the synthetic test files inside the running sandbox.
    tesseract target/preview.png stdout --psm 6
    flatpak documents
    flatpak enter "$id" sh -c '
        echo "Sandbox runtime $XDG_RUNTIME_DIR"
        ls -ld /run/user/* "$XDG_RUNTIME_DIR"/doc
        for proc in /proc/[0-9]*; do
            if [ "$(cat "$proc/comm")" = plain-clean ]; then
                tr "\000" "\n" < "$proc/cmdline"
                xargs -0 -r stat < "$proc/cmdline"
            fi
        done'
    exit 1
fi
sha256sum --check target/originals.sha256
python3 scripts/idle.py | tee dist/idle.txt
flatpak kill "$id"
