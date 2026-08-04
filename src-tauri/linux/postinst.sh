#!/bin/sh
# Make /dev/uinput usable by the logged-in user straight away, so auto-paste
# works on Wayland without a reboot. The udev rule and modules-load.d snippet
# shipped with the package handle every subsequent boot; this only covers the
# currently running system. See 60-handy-uinput.rules for the rationale.
set -e

modprobe uinput 2>/dev/null || true

if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules 2>/dev/null || true
    udevadm trigger --subsystem-match=misc --sysname-match=uinput 2>/dev/null || true
fi

exit 0
