# E1 — BSC driver lifetime test under QEMU and KASAN

**Proposed test, pending guest execution.** Exercise the production
[driver](../kernel/bcm27xx_bsc_target.c) during platform unbind with an open
file. Use a disposable ARM64 Linux guest with Generic KASAN. Leave the host
kernel, Pi services and physical devices alone. No QEMU rebuild is needed
for this idle-device experiment.

**Preflight evidence.** On Apple silicon, QEMU 11.2.0 generated the device
tree and its paused monitor read back the idle register values below with
both HVF and TCG. The unverified steps are the Linux build, guest mappings,
driver probe and lifetime assertions. Record a pass only after the guest
checks below succeed.

## How the fixture works

QEMU's [Pi model](https://github.com/qemu/qemu/blob/v11.2.0/hw/arm/bcm2835_peripherals.c)
leaves the SPI/BSC **target** block unimplemented. The ordinary I²C
controllers have a different register interface. Use [ARM virt](https://www.qemu.org/docs/master/system/arm/virt.html)
and supply a synthetic platform device instead.

- QEMU provides 2 GiB from `0x40000000` to `0xbfffffff`. The Linux
  `mem=1984M` limit excludes the top 64 MiB from the guest allocator.
  A 64-byte register window at `0xbf000000` lies in that excluded area.
  These addresses are for this exact VM configuration only.
- The [generic loader](https://www.qemu.org/docs/master/system/generic-loader.html)
  sets the 32-bit flags register at offset `0x10` to `0x12` (RX and TX
  FIFOs empty). A zero value can trap the driver in its RX drain loop.
  The driver can store configuration words. No hardware changes the flags.
- Two empty pinctrl states stand in for pin switching. The device inherits
  the root GIC interrupt parent and reserves unused SPI 100, level high.
  It never asserts an interrupt. READY is omitted. The real hrtimer runs.
- The guest runs the real file operations, locks, reference counting,
  waiter wakeup, platform removal and device-managed resource cleanup.
  This cannot qualify IRQ races, FIFO traffic, GPIO or electrical timing.
  Keep the [physical bench checks](hardware-test-plan.md#unbind-with-a-live-file)
  separate.

## 1. Prepare the machine on the Mac

Use Bash, QEMU for AArch64 and the device-tree tools (`brew install qemu dtc`
if missing). Use a new directory. Keep the same machine, accelerator, CPU
and RAM settings for generating the DTB and booting it. For software
emulation replace `-accel hvf -cpu host` with `-accel tcg -cpu cortex-a72`.

```bash
set -euo pipefail
work=$(mktemp -d "${TMPDIR:-/tmp}/bsc-e1.XXXXXX")
cd "$work"
pwd
qemu-system-aarch64 --version
qemu=(qemu-system-aarch64 -machine virt,gic-version=3 -accel hvf -cpu host
      -m 2048 -smp 2 -nodefaults -display none -nic none -no-reboot)
idle=(-dtb idle.dtb -device loader,addr=0xbf000010,data=0x12,data-len=4)
"${qemu[@]}" -machine dumpdtb=virt.dtb -serial stdio -monitor none
fdtget -tx virt.dtb /memory@40000000 reg
fdtget -tx virt.dtb / interrupt-parent
fdtget -tx virt.dtb /intc@8000000 phandle
```

Expect `0 40000000 0 80000000` and matching interrupt-parent and GIC
phandle values. Check the [virt IRQ map](https://github.com/qemu/qemu/blob/v11.2.0/hw/arm/virt.c)
before using another QEMU version. Do not apply the Pi overlay to this board.

```bash
cp virt.dtb idle.dtb
node=/bsc-target@bf000000
fdtput -c idle.dtb "$node"
fdtput -t s idle.dtb "$node" compatible brcm,bcm27xx-bsc-target
fdtput -t x idle.dtb "$node" reg 0 bf000000 0 40
fdtput -t i idle.dtb "$node" interrupts 0 100 4
fdtput -t s idle.dtb "$node" pinctrl-names active idle
fdtput idle.dtb "$node" pinctrl-0
fdtput idle.dtb "$node" pinctrl-1
fdtput -t i idle.dtb "$node" brcm,poll-interval-ns 500000
fdtget -tx idle.dtb "$node" reg
fdtget -ti idle.dtb "$node" interrupts
fdtget -p idle.dtb "$node"
printf 'xp /10wx 0xbf000000\nquit\n' | "${qemu[@]}" "${idle[@]}" -S -serial none -monitor stdio
```

Expect `0 bf000000 0 40`, `0 100 4`, both pin state properties and a
memory dump with only the word at `bf000010` set to `00000012`. Stop on
any mismatch. The monitor check runs with the CPUs paused.

## 2. Build the guest artifacts

Use a separate ARM64 Linux build environment with GNU make, GCC with static
libc, binutils, flex, bison, bc, Perl, Python 3, OpenSSL and libelf development
headers. Use a clean, pinned Linux 6.18.y Git source tree and a clean checkout
of this repository containing `81bb2c6` or its successor. Use the exact
same kernel tree, output and configuration for the image and module.
Run from the repository root in Bash. Set `LINUX` to the absolute path of
the Linux sources. Nothing is installed into the build host's kernel.

```bash
set -euo pipefail
: "${LINUX:?Set LINUX to the kernel source tree}"
test "$(uname -m)" = aarch64
git merge-base --is-ancestor 81bb2c6 HEAD
repo=$PWD
out=$(mktemp -d /tmp/bsc-build.XXXXXX)
echo "$out"
git rev-parse HEAD
git -C "$LINUX" rev-parse HEAD
make -C "$LINUX" O="$out" defconfig
"$LINUX/scripts/config" --file "$out/.config" \
  -e KASAN -e KASAN_GENERIC -e KASAN_OUTLINE -e KASAN_VMALLOC \
  -e STACKTRACE -e KALLSYMS -e PROC_FS -e SYSFS -e DEVTMPFS \
  -e MODULES -d MODULE_SIG_FORCE -e BLK_DEV_INITRD -e OF \
  -e SERIAL_AMBA_PL011 -e SERIAL_AMBA_PL011_CONSOLE -e HIGH_RES_TIMERS
make -C "$LINUX" O="$out" olddefconfig
for opt in KASAN KASAN_GENERIC KASAN_VMALLOC STACKTRACE KALLSYMS PROC_FS \
           SYSFS DEVTMPFS MODULES BLK_DEV_INITRD OF SERIAL_AMBA_PL011_CONSOLE; do
    grep -qx "CONFIG_$opt=y" "$out/.config" || { echo "Missing $opt"; exit 1; }
done
make -C "$LINUX" O="$out" -j4 Image modules
mkdir "$out/mod"
cp kernel/{Makefile,bcm27xx_bsc_target.c,bsc_target_uapi.h} "$out/mod/"
make -C "$LINUX" O="$out" M="$out/mod" modules
nm -u "$out/mod/bcm27xx_bsc_target.ko" | grep __asan
```

Check for instrumentation in the module as well as in the
[KASAN kernel](https://docs.kernel.org/dev-tools/kasan.html). Keep the
kernel configuration and both revisions with the results.

## 3. Package a single-purpose guest

The packaging command extracts the following C example from this guide.
It runs as PID 1 only inside the disposable guest. It uses a single open
file inherited across fork because a second independent open must fail.
Checking the child's kernel stack avoids using a fixed sleep as evidence
that the reader blocked. A missing stack or timer tick invalidates the run.

```c
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <glob.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>
#include "bsc_target_uapi.h"

#define DIR "/sys/bus/platform/drivers/bcm27xx-bsc-target/"
#define DEV "/dev/bsc-target0"
#define CHECK(x) do { if (!(x)) { \
    fprintf(stderr, "E1 FAIL line %d: %s errno=%d\n", __LINE__, #x, errno); \
    _exit(1); } } while (0)
#define GONE(x) CHECK((x) == -1 && errno == ENODEV)

static void change_binding(const char *path, const char *name)
{
    int fd = open(path, O_WRONLY);
    CHECK(fd >= 0);
    CHECK(write(fd, name, strlen(name)) == (ssize_t)strlen(name));
    CHECK(close(fd) == 0);
}

static int open_target(void)
{
    struct bsc_target_info info;
    int fd = open(DEV, O_RDWR);
    CHECK(fd >= 0);
    CHECK(ioctl(fd, BSC_TARGET_IOC_GET_INFO, &info) == 0);
    CHECK(info.abi_version == BSC_TARGET_ABI_VERSION);
    return fd;
}

int main(void)
{
    CHECK(getpid() == 1);
    setbuf(stdout, NULL);
    CHECK(mount("proc", "/proc", "proc", 0, NULL) == 0);
    CHECK(mount("sysfs", "/sys", "sysfs", 0, NULL) == 0);
    CHECK(mount("devtmpfs", "/dev", "devtmpfs", 0, NULL) == 0);
    int module = open("/bsc.ko", O_RDONLY);
    CHECK(module >= 0);
    CHECK(syscall(SYS_finit_module, module, "", 0) == 0);
    CHECK(close(module) == 0);
    glob_t paths = {0};
    CHECK(glob(DIR "*bf000000*", 0, NULL, &paths) == 0);
    CHECK(paths.gl_pathc == 1);
    const char *name = strrchr(paths.gl_pathv[0], '/') + 1;
    printf("E1 device %s\n", name);
    int fd = open_target();
    CHECK(open(DEV, O_RDWR) == -1 && errno == EBUSY);
    pid_t child = fork();
    CHECK(child >= 0);
    if (child == 0) {
        char buf[8192];
        GONE(read(fd, buf, sizeof(buf)));
        CHECK(close(fd) == 0);
        _exit(0);
    }
    char path[64], stack[4096];
    snprintf(path, sizeof(path), "/proc/%d/stack", (int)child);
    struct bsc_target_stats stats;
    int ready = 0;
    for (int i = 0; i < 500 && !ready; i++) {
        usleep(10000);
        int s = open(path, O_RDONLY);
        CHECK(s >= 0);
        ssize_t n = read(s, stack, sizeof(stack) - 1);
        CHECK(n > 0);
        stack[n] = 0;
        CHECK(close(s) == 0);
        CHECK(ioctl(fd, BSC_TARGET_IOC_GET_STATS, &stats) == 0);
        char stat_path[64], state;
        snprintf(stat_path, sizeof(stat_path), "/proc/%d/stat", (int)child);
        FILE *stat = fopen(stat_path, "r");
        CHECK(stat != NULL);
        CHECK(fscanf(stat, "%*d %*s %c", &state) == 1);
        CHECK(fclose(stat) == 0);
        ready = state == 'S' && stats.timer_runs &&
                strstr(stack, "bsc_read_message");
    }
    CHECK(ready);
    printf("E1 reader in driver, timer active\n");
    change_binding(DIR "unbind", name);
    int status;
    CHECK(waitpid(child, &status, 0) == child);
    CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 0);
    char byte = 0;
    struct bsc_target_info info;
    GONE(read(fd, &byte, 1));
    GONE(write(fd, &byte, 1));
    GONE(ioctl(fd, BSC_TARGET_IOC_GET_INFO, &info));
    GONE(ioctl(fd, BSC_TARGET_IOC_GET_STATS, &stats));
    GONE(ioctl(fd, BSC_TARGET_IOC_CLEAR_STATS));
    GONE(ioctl(fd, BSC_TARGET_IOC_RECOVER));
    struct pollfd p = { .fd = fd, .events = POLLIN | POLLOUT };
    CHECK(poll(&p, 1, 0) == 1);
    CHECK(p.revents == (POLLERR | POLLHUP));
    CHECK(close(fd) == 0);
    change_binding(DIR "bind", name);
    CHECK(close(open_target()) == 0);
    globfree(&paths);
    puts("E1 PASS unbind, final close, rebind and reopen");
    reboot(RB_POWER_OFF);
    return 1;
}
```

Build a static initramfs without a shell or network utilities. Use paths
without spaces in the archive manifest.

```bash
awk '/^```c$/ { emit=1; next } /^```$/ && emit { exit } emit' \
    "$repo/docs/qemu-kasan.md" > "$out/init.c"
gcc -static -O2 -Wall -Wextra -I "$repo/kernel" "$out/init.c" -o "$out/init"
cat > "$out/manifest" <<EOF
dir /dev 0755 0 0
nod /dev/console 0600 0 0 c 5 1
dir /proc 0555 0 0
dir /sys 0555 0 0
file /init $out/init 0755 0 0
file /bsc.ko $out/mod/bcm27xx_bsc_target.ko 0644 0 0
EOF
"$out/usr/gen_init_cpio" "$out/manifest" > "$out/initramfs.cpio"
cd "$out"
cp arch/arm64/boot/Image .
sha256sum Image initramfs.cpio .config mod/bcm27xx_bsc_target.ko
```

## 4. Boot, inspect and repeat

Place the two generated artifacts `Image` and `initramfs.cpio` in the
Mac's working directory from step 1. Compare the image and archive
hashes with the Linux output.
In the same Mac Bash session, use GNU `timeout` (or `gtimeout` from
Homebrew coreutils). Do not omit the memory limit or the loader. Use a
fresh log for each run.

```bash
cd "$work"
shasum -a 256 Image initramfs.cpio idle.dtb
limit=$(command -v timeout || command -v gtimeout)
log=$(mktemp "$work/serial.XXXXXX")
echo "$log"
"$limit" -k 10s 300s "${qemu[@]}" "${idle[@]}" \
  -monitor none -serial stdio -kernel Image -initrd initramfs.cpio \
  -append 'console=ttyAMA0 rdinit=/init mem=1984M kasan.fault=panic panic=1' \
  2>&1 | tee "$log"
grep -F 'E1 PASS' "$log"
if grep -Ei 'BUG:|Oops:|Kernel panic|E1 FAIL|WARNING:|(soft|hard) lockup' "$log"; then
    echo 'Inspect the serial log before accepting this run'
    exit 1
fi
```

Require a clean poweroff within the timeout, KASAN initialization, the
expected platform device, the reader/timer marker and the final pass line.
Inspect the full log. A QEMU exit status alone cannot distinguish a panic
from a clean shutdown with `-no-reboot`. Preserve failures and record the
accelerator, QEMU version, kernel configuration, revisions, hashes and
number of successful cold boots. Repeat with TCG if HVF is unavailable,
regenerating the device tree and repeating preflight.

If probe fails, check the guest memory limit, GIC parent, SPI allocation,
pinctrl states and module version. If the reader never blocks, check the
flags word and stack visibility. If guest RAM cannot stand in for MMIO,
stop and use a device model. Keep the production driver unchanged.

## Adding an active device model to QEMU

A programmable FIFO, interrupt source or register side effects require
more than this static fixture. For a native QEMU implementation, use a
separate QEMU source checkout and build directory. Keep the model
separate from the driver.

1. Implement a QOM `SysBusDevice` in a new `hw/misc/bsc-target.c`. Define
   [MMIO callbacks](https://www.qemu.org/docs/master/devel/memory.html)
   with `MemoryRegionOps`, initialize the register region with
   `memory_region_init_io` and expose it and an IRQ with
   `sysbus_init_mmio` and `sysbus_init_irq`. Model reset, FIFO flags,
   masks and interrupt acknowledgement.
2. Add the source to `hw/misc/meson.build` and select it via Kconfig.
   Instantiate it behind a test-only machine option in `hw/arm/virt.c`.
   Use a free MMIO range outside RAM, wire an unused SPI to the GIC and
   generate the matching device-tree node. Drop the RAM fixture and loader.
3. Build a separate `aarch64-softmmu` binary and run device tests before
   booting the guest. Keep the packaged QEMU installation intact.

[QEMU modules](https://www.qemu.org/docs/master/devel/modules.html) use
build-generated metadata. There is no general stable drop-in ABI for a
new board peripheral. [vfio-user](https://www.qemu.org/docs/master/interop/vfio-user.html)
and [vhost-user](https://www.qemu.org/docs/master/interop/vhost-user.html)
support external device processes with compatible front ends.
[TCG plugins](https://www.qemu.org/docs/master/devel/tcg-plugins.html)
instrument translated execution. None directly supplies this platform
device to the stock HVF guest.
