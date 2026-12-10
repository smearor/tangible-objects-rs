# Setup

`--filter` grabs the physical touchscreen (`EVIOCGRAB`) and re-emits the
filtered stream on a uinput clone — both operations need device
permissions, but **not root**.

## Required permissions

| Resource | Device node | Access |
|----------|-------------|--------|
| Physical touchscreen | `/dev/input/eventN` | read + write (grab) |
| Virtual clone | `/dev/uinput` | read + write |

## User groups (quick setup)

```bash
sudo usermod -aG input,uinput $USER
# re-login or: newgrp input
```

If your distro has no `uinput` group, create it with the udev rule
below.

## udev rule (persistent, recommended)

```bash
sudo groupadd -f uinput
sudo usermod -aG uinput,input $USER
```

`/etc/udev/rules.d/99-tangible-objects.rules`:

```udev
# uinput for the virtual touchscreen clone
KERNEL=="uinput", GROUP="uinput", MODE="0660"

# Touchscreens readable/grabbed by the input group (usually the default)
SUBSYSTEM=="input", KERNEL=="event[0-9]*", GROUP="input", MODE="0660"
```

```bash
sudo udevadm control --reload-rules
sudo udevadm trigger
```

## Verify

```bash
ls -l /dev/uinput /dev/input/event4
id | grep -o 'input\|uinput'
```

Expected: `crw-rw---- root uinput` on `/dev/uinput`, `root input` on the
event node, and both groups on your user.

## Kernel module

`uinput` is usually loaded automatically. If `/dev/uinput` is missing:

```bash
sudo modprobe uinput
echo uinput | sudo tee /etc/modules-load.d/uinput.conf
```

## systemd

The proxy runs as a normal user once permissions are in place — no
root. For a **system** unit, set `User=` to the service account plus
`SupplementaryGroups=input uinput`. For a **user** unit (the shipped
`tangible-objectsd.service`), nothing is needed: the service already
runs with the login user's groups — `SupplementaryGroups=` can only
name groups the user belongs to and fails with exit `216/GROUP`
otherwise.
