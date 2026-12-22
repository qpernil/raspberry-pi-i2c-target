# Raspberry Pi I²C target

Hostnames and device/account identifiers below are illustrative; replace them with your own configured values.

The Rust tools require Rust 1.95 or newer. CI checks that minimum alongside stable Rust.

[![CI](https://github.com/qpernil/raspberry-pi-i2c-target/actions/workflows/ci.yml/badge.svg)](https://github.com/qpernil/raspberry-pi-i2c-target/actions/workflows/ci.yml)

An interrupt-driven Linux I²C target driver and crate-dependency-free Rust tools for
Raspberry Pi. A Pi 3B/3B+ or Pi 4B acts as the target; a Pi 4 or Pi 5 running
Linux can act as the controller through the standard `/dev/i2c-1` interface.

The project contains two target implementations:

| Implementation | Transfer size | Timing model | Intended use |
| --- | ---: | --- | --- |
| Linux kernel driver | Up to 8192 bytes | FIFO interrupts plus a high-resolution tail timer | Long transfers and stress testing |
| Direct Rust `/dev/mem` target | 15-byte application payload | Every transaction fits in the 16-byte hardware FIFO | Small, dependency-free demonstration |

The kernel driver is the recommended path for long messages. It exposes
`/dev/bsc-target0`; the Rust responder owns its temporary overlay/module
lifecycle and never changes the boot configuration. Its 1,024-record receive
ring occupies about 8 MiB, keeps the newest traffic when full, and gives slow
userspace consumers substantial time to catch up.

Request/response mode requires active-low, open-drain READY. A request
acknowledges request acceptance with a READY deasserting edge; the following
assertion announces its response. The controller can release the shared bus
while the target computes. Normal exchanges keep BSC enabled in I2C mode;
explicit recovery clears abandoned responses before further normal requests.
See [explicit recovery](docs/response-transport.md) and the
[exchange contract](docs/architecture.md#character-device-contract).

Receive-only OLED workloads retain the original two-wire interface and receive
ring. The separate direct-MMIO demonstration is unchanged.

Hardware validation requirements and results are in the
[bench plan](docs/hardware-test-plan.md). Shared-bus HSM/PQC concurrency
remains unqualified.

## Supported hardware

| Role | Models | Operating-system interface |
| --- | --- | --- |
| Target | Raspberry Pi 3B/3B+, Raspberry Pi 4B | BCM SPI/BSC target peripheral |
| Controller | Raspberry Pi 4B, Raspberry Pi 5 | Linux `i2c-dev` on `/dev/i2c-1` |

Pi 5 is supported as a controller, not as a target. The target peripheral has a
16-byte FIFO, no DMA, no clock stretching, and only supports 7-bit addresses.
The Rust tools build on both Raspberry Pi OS and Ubuntu. The kernel target
module must always be built on the target machine against its running kernel.

## Wiring

Power down both boards before wiring.

| Signal | Controller | Pi 3 target | Pi 4 target |
| --- | --- | --- | --- |
| SDA | GPIO2, physical pin 3 | GPIO18, pin 12 | GPIO10, pin 19 |
| SCL | GPIO3, physical pin 5 | GPIO19, pin 35 | GPIO11, pin 23 |
| Ground | pin 6 | pin 6 | pin 6 |

Do **not** connect the boards' 3.3 V or 5 V power pins to each other. Both use
3.3 V signalling. GPIO2 and GPIO3 on a standard controller board already have
physical I²C pull-ups, so do not add another set initially.

Target-pin conflicts:

- Pi 3 GPIO18/19 must not simultaneously be assigned to PCM/I²S, PWM, or a
  conflicting SPI overlay.
- Pi 4 GPIO10/11 are shared with SPI0 and must not simultaneously be assigned
  to that peripheral.

## Architecture

```text
controller-long (Rust)          target-driver or virtual-display (Rust)
          │                                      │
          ▼                                      ▼
    /dev/i2c-1                            /dev/bsc-target0
          │                                      │
 Linux controller driver             bcm27xx_bsc_target.ko
          │                                      │
          └──────── SDA / SCL / GND ─────────────┘
```

The controller uses the normal in-kernel Raspberry Pi I²C controller driver.
The target uses the separate BCM SPI/BSC target peripheral. The target driver
services its three-quarter-full receive threshold in hard-IRQ context; a 300 µs
high-resolution timer, active only while the character device is open, catches
short tails and STOP completion. Because the BSC peripheral does not expose a
reliable software STOP event, very short STOP-to-START gaps can be missed and
adjacent controller writes can appear in one character-device record. Protocol
consumers must parse a byte stream rather than equating `read()` calls with
electrical I²C transactions.

See [Architecture and lifecycle](docs/architecture.md) for the driver boundary,
pin states, transactions, and limitations.

## Controller setup

Enable `/dev/i2c-1` on the controller. On Ubuntu, add this beneath `[all]` in
`/boot/firmware/config.txt`:

```ini
dtparam=i2c_arm=on,i2c_arm_baudrate=400000
```

Reboot and verify:

```sh
ls -l /dev/i2c-1
sudo usermod -aG i2c "$USER"
```

Start a new login session after changing group membership. A quick controller
probe is:

```sh
i2cdetect -y 1
```

The target appears only while its character device is open.

## Source and builds

The default `display` feature links the virtual display against SDL2
(`libsdl2-dev` on Debian or Ubuntu, `brew install sdl2` on macOS).
Use `cargo test --locked --no-default-features` or build with
`--no-default-features` to omit the display and its SDL2 dependency.

GitHub `main` is the source of truth. Clone it once on each machine and update
that checkout rather than copying source files between boards:

```sh
git clone https://github.com/qpernil/raspberry-pi-i2c-target.git
cd raspberry-pi-i2c-target

# Later updates
git pull --ff-only
```

The Rust programs have no Cargo dependencies. Build them locally on each
capable host, including Raspberry Pi OS and Ubuntu:

```sh
cargo build --release --locked --bins
```

This repository does not distribute prebuilt helper executables. The lab's
`i2c-target-1` and `i2c-target-2` consume only the supervisor and I2C HSM
prebuilts from their respective repositories; never run Rust builds on those
two memory-constrained hosts. Other lab hosts build their own Rust programs.

The kernel module and overlays are never distributed as prebuilts. On every Pi
3 or Pi 4 target, build them locally so the Makefile uses the running kernel's
headers automatically:

```sh
test -e "/lib/modules/$(uname -r)/build"
make -C kernel
```

Re-run `make -C kernel` after pulling driver changes or installing a new kernel.
The loader defaults to `kernel/`, prints the selected directory, and refuses to
load missing artifacts or outputs older than their source. An explicit artifact
directory remains available for advanced use.

Automating the per-kernel rebuild with DKMS is a possible future improvement.
The current experimental workflow intentionally keeps the build and installation
explicit; see [the kernel driver documentation](kernel/README.md#future-dkms-integration).

## Run the kernel target

Start the target first, using the locally built executable:

```sh
sudo ./target/release/target-driver --ready-gpio 17
```

The default address is `0x13`. Override the address and, when necessary, the
directory containing the `.ko` and `.dtbo` artifacts:

```sh
sudo ./target/release/target-driver --ready-gpio 17 0x24 ./kernel
```

Response mode requires a target GPIO for the READY handshake. GPIO numbers use
the BCM numbering scheme; GPIO17 is only an example:

```sh
sudo ./target/release/target-driver --ready-gpio 17 0x24 ./kernel
```

Wire that GPIO to an input on the controller and enable the controller input's
pull-up. After request cleanup acknowledgment, the active-low output indicates a response
when low: one response
is published to hardware and available to read. Do not select GPIO18/19 on a Pi 3 target or GPIO10/11
on a Pi 4 target because those pins carry this driver's SDA/SCL signals. No
READY GPIO is acquired unless `--ready-gpio` is supplied.

The Rust application detects Pi 3 versus Pi 4, applies the matching runtime
overlay, loads the module, opens `/dev/bsc-target0`, and removes the module and
overlay on ordinary exit. Commands below use `./target/release/target-driver`.

For write-only peripherals such as displays, use receive-only mode. The target
ACKs controller writes and drains complete transactions without queueing reply
data:

```sh
sudo ./target/release/target-driver --receive-only 0x3c ./kernel
```

`--no-answer` is accepted as an alias. Receive-only mode prints a compact
running transaction/byte total instead of dumping binary payloads.

The virtual display is a separate, self-contained executable. It loads the
kernel target itself, opens `/dev/bsc-target0` directly, reconstructs the
framebuffer, and owns the SDL window. It neither launches nor communicates with
the echo program. SH1106 and open-drain button outputs on GPIO5/GPIO26 are the
defaults for the validated Virtual Trezor setup:

```sh
sudo -E ./target/release/virtual-display 0x3c ./kernel
```

Select SSD1306 explicitly when needed:

```sh
sudo -E ./target/release/virtual-display --display=ssd1306 0x3c ./kernel
```

The display mode defaults to address `0x3c`, so the explicit address can be
omitted. It requires the SDL2 runtime; building it requires `libsdl2-dev`.
Run it from a terminal inside the target Pi's graphical login so `sudo -E`
preserves the Wayland/X11 session variables.

The parser consumes bytes incrementally and does not assume one character
device read per controller write. It handles merged or fragmented command/data
messages and writes directly into one canonical 1,024-byte framebuffer.
SSD1306 uses its declared column/page rectangle to determine payload length;
partial writes preserve all pixels outside that rectangle. SH1106 I2C writes
from `display-backends` declare their range with an ending-column address pair
followed by a starting-column pair. These are native SH1106 commands sent
identically to physical and virtual displays, adding two bytes per changed
page while preserving the minimal pixel payload. Legacy full-width SH1106
pages remain supported; unframed short SH1106 writes cannot be decoded reliably
when kernel records merge.

SSD1306 presents after each complete rectangle payload. SH1106 is presented after page 7, at
a wrap to a lower-numbered page when page 7 was missing, or after a 75 ms idle
timeout for an incomplete frame. The timeout is measured from its first
update and is checked even while traffic continues, so repeated partial updates
cannot indefinitely postpone rendering. Missing pixels retain their previous
contents.

SDL expands that monochrome display RAM directly into a streaming ARGB texture.
Rendering is lossless: it does not intentionally skip controller frames. Vsync
is off by default. Enable it experimentally with `--vsync`:

```sh
sudo -E ./target/release/virtual-display --display=sh1106 --vsync 0x3c ./kernel
```

Vsync can make motion smoother when the monitor refresh is suitable, but a 40 Hz
source cannot have perfectly even cadence on a fixed 60 Hz display. If SDL falls
behind, raw records accumulate in the kernel ring; the driver evicts the oldest
record only when all 1,024 slots are occupied.

By default the viewer requests GPIO5/GPIO26 as active-low open-drain button
outputs. Holding the left, middle, or right third of the SDL window drives the
left, both, or right output respectively. Override them with
`--button-outputs=LEFT,RIGHT`, or release all button GPIOs with
`--no-button-outputs`:

```sh
sudo -E ./target/release/virtual-display --button-outputs=6,27 0x3c ./kernel
sudo -E ./target/release/virtual-display --no-button-outputs 0x3c ./kernel
```

Set an application-specific window title with `--title TEXT`; otherwise the
title defaults to `Virtual I2C display - <controller>`.

The SDL view applies the segment/COM orientation used by the physical display
while leaving received framebuffer bytes unchanged.

### Launch an unprivileged device profile

Production workers use the installed `usb-gadget-supervisor` directly. A
root-owned `bsc-target` resource in the device profile declares the module,
model-specific overlays, target pins, address, READY GPIO, and kernel artifact
directory. The supervisor selects exactly one matching model variant, loads the
overlay and module, opens `/dev/bsc-target0`, passes FD 3, and drops the worker
to its configured account. Worker shutdown closes the device before the
supervisor unloads the module and overlay.

The standalone `target-driver` remains a diagnostic echo or receive-only
responder and is not part of the profile service path. See the
[Virtual YubiHSM setup](https://github.com/qpernil/virtual-yubihsm/blob/main/docs/i2c.md#manual-bench-test)
for the root-owned artifact installation, profile, foreground command, and
systemd service recipe.

### Idle pin policy

Loading but not opening the device leaves the existing GPIO configuration
untouched. Opening selects ALT3 with no internal pulls. Final close selects an
input state whose pull policy comes from the overlay/application:

```sh
sudo ./target/release/target-driver --ready-gpio 17 --idle-pull none  # default
sudo ./target/release/target-driver --ready-gpio 17 --idle-pull down
sudo ./target/release/target-driver --ready-gpio 17 --idle-pull up
```

The C driver contains no hardcoded idle-pull policy. The equivalent direct
overlay parameters are `idle_pull=0`, `1`, and `2`.

### Forced termination and stale cleanup

Linux closes a process's descriptors after `SIGKILL`. The driver's final-close
handler stops its timer, disables BSC and interrupts, clears queued I/O, and
applies the configured idle state. The module and overlay remain registered but
inert because userspace cleanup could not run.

Remove an inert or manually loaded instance with:

```sh
sudo ./target/release/target-driver --unload
```

The command is harmless when nothing is loaded. It refuses if another process
still has the device open. Only one independent application may open the target
device at a time; additional opens return `EBUSY`.

## Send a long transfer

With the target responder running, invoke this on the controller:

```sh
./target/release/controller-long \
  "a message longer than the sixteen byte hardware FIFO" \
  0x13 \
  /dev/i2c-1
```

The controller writes one message, waits 20 ms for userspace to queue a reply,
then reads `ACK: ` followed by the original message. Requests may contain up to
8187 bytes so the prefixed response remains within the driver's 8192-byte limit.

## Direct userspace demonstration

The original Rust-only target maps the hardware through `/dev/mem`. It avoids
active-transfer scheduling risk by keeping each framed transaction within the
16-byte FIFO.

Target:

```sh
sudo ./target/release/target 0x13
```

Controller:

```sh
./target/release/controller "hello Pi 3" 0x13 /dev/i2c-1
```

This mode permits commands and replies of at most 15 payload bytes. Do not run
it at the same time as the kernel target.

## Diagnostics

Inspect the device, IRQ, GPIO state, and cumulative driver counters:

```sh
ls -l /dev/bsc-target0
grep bsc-target /proc/interrupts
cat /sys/bus/platform/drivers/bcm27xx-bsc-target/*/stats

# Pi 3 target
pinctrl get 18-19

# Pi 4 target
pinctrl get 10-11
```

Important counters include receive overruns/drops, transmit underruns/short
reads, hardware interrupts, and timer callbacks. `timer_runs` remains unchanged
while the character device is closed.

## Limitations

- The target hardware cannot stretch SCL and has no DMA. Hard-IRQ servicing
  greatly reduces scheduling risk but cannot create a mathematical no-overrun
  guarantee on a general-purpose Linux kernel.
- A response must be queued before the controller starts reading. The example
  protocol therefore uses separate write and read transactions with a processing
  gap; a repeated START cannot wait for userspace to generate a response.
- This is a single-controller, single-responder demonstration. Production use
  should add framing, lengths, checksums/CRC, sequence numbers, timeouts, retries,
  and idempotency.
- Current wired qualification covers delayed and simultaneous exchanges at the
  configured 400 kHz rate. The complete 100 kHz matrix, sustained
  multi-million-byte load, and electrical margins in the
  [hardware validation plan](docs/hardware-test-plan.md) remain open.

## Troubleshooting

- `/dev/i2c-1: Permission denied`: add the controller user to the `i2c` group
  and start a new login session.
- `Remote I/O error`: the target did not acknowledge. Check that the responder
  has the device open, verify the address and model-specific target pins, and
  confirm common ground.
- `target module is already loaded`: run `target-driver --unload`; it will refuse
  if an active process owns the device.
- Missing `.ko` or `.dtbo`: run `make -C kernel` on the target with matching
  kernel headers installed.
- After a kernel update: rebuild before attempting `insmod`; modules are tied to
  the kernel version/configuration against which they were compiled.

## Documentation

- [Kernel driver interface and build details](kernel/README.md)
- [Architecture and lifecycle](docs/architecture.md)
- [Hardware and oscilloscope validation plan](docs/hardware-test-plan.md)
- [QEMU and KASAN driver lifetime test procedure](docs/qemu-kasan.md)

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) before proposing changes. Report
security-sensitive findings according to [SECURITY.md](SECURITY.md), not in a
public issue.

## License

The Rust applications and documentation are licensed under either the
[MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your
option. The kernel module and overlays are licensed under GPL-2.0-only; the UAPI
header carries GPL-2.0 WITH Linux-syscall-note. Individual source-file SPDX
identifiers are authoritative.
