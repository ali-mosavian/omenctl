# omenctl

A Linux command-line tool for HP OMEN desktop cooling, TracerLED case lighting and ENE RGB memory. Each feature works independently. **Lighting needs only the CLI.** Fan control requires a matching board and BIOS, a kernel module and, for automatic startup, systemd.

## Supported hardware

| Feature | Requirements | Verified on hardware |
|---|---|---|
| Fan speeds and control | HP `OMEN 30L Desktop GT13-1xxx`, board `886C`, BIOS `F.10`. The driver checks all four identifiers, including vendor `HP`. | Core i7-11700K, Ubuntu 24.04 x86-64, Linux 6.8 |
| Adaptive cooling | Same board, Intel `coretemp` with eight cores and one package reporting 100°C critical temperature, thermal counters for 16 logical CPUs | CPU and rear fan control. Front fan and pump monitoring only |
| Case lighting | USB TracerLED `103c:84fd` with the matching 57-byte HID report layout | All-off confirmed on the OMEN 30L. Individual zone wiring may vary |
| RAM lighting | ENE `DIMM_LED-0102` or `DIMM_LED-0103` (up to five LEDs), or `AUDA0-E6K5-0101` (up to ten). Intel I801 or PIIX4 SMBus | Four G.Skill Trident Z RGB DDR4 sticks, `DIMM_LED-0103` on I801. Other listed combinations are untested |

The kernel driver writes hardware registers specific to this firmware. Keep its model checks intact. GPU logos and laptop fan controllers are outside the tool’s scope.

## Install the CLI

Use Linux x86-64, Git, GNU Make, a C compiler and Rust 1.89 or newer with Cargo. On Ubuntu, install the build tools below. If Rust is missing or too old, install the stable toolchain with [rustup](https://rustup.rs/).

```sh
sudo apt update
sudo apt install git build-essential
rustc --version
git clone https://github.com/ali-mosavian/omenctl.git
cd omenctl
make
cargo test --locked
sudo make install
omenctl detect
```

Build as your normal user. Run the remaining `make` commands from the checkout. Installation alone does not start a service or change any hardware settings.

## Find available controls

| Command | What it tells you |
|---|---|
| `omenctl detect` | Board and BIOS match, fan driver and sensor availability, TracerLED zones to try and supported SMBus adapters. No RAM address scan |
| `omenctl detect --fans` | Checks board and adaptive sensor prerequisites before driver installation. Exits nonzero on a mismatch |
| `sudo omenctl status` | Temperatures, RPM, duty, ownership and current limits for manual pulses. Requires the fan driver |
| `omenctl rgb status` | Case controller identity, possible zones, effects and brightness levels |
| `sudo omenctl ram status` | ENE controller, LED count, current mode, stored speed and palette at bus 0, address `0x77`. Use only for a known ENE lighting endpoint |

Use `omenctl --help` for the command list or `omenctl help ram`, `omenctl rgb --help`, `omenctl fan --help` and `omenctl quiet --help` for examples. Device access may require sudo.

## Optional fan driver and boot service

First check compatibility. If `coretemp` is missing, try `sudo modprobe coretemp` and check again. On a matching Ubuntu system with systemd, install DKMS and the headers for the running kernel.

```sh
omenctl detect --fans
sudo apt install dkms linux-headers-$(uname -r) mokutil
mokutil --sb-state
sudo make install-fans
sudo modprobe omen886c
sudo omenctl status
```

The installer stages the driver sources and service, checks prerequisites and uses DKMS to build the module. DKMS can rebuild it for new kernels with matching headers. Check `dkms status -m omen886c` after a kernel upgrade.

**Secure Boot.** If the kernel rejects the module signing key, follow [Ubuntu’s MOK enrollment instructions](https://documentation.ubuntu.com/security/security-features/platform-protections/secure-boot/). Enrollment may require a reboot. Retry the last two commands after enrollment. Keep firmware cooling in charge until the driver loads and the readings look plausible.

### Start now and on every boot

```sh
sudo systemctl enable --now omen-fan.service
systemctl is-enabled omen-fan.service
systemctl status omen-fan.service
```

Expect `active (running)`. At idle, `Firmware cooling, monitoring` is normal. Under load, `Adaptive fan curve` means the driver controls the CPU and rear fans. The service loads the module at startup and monitors cooling even when no override is active. It does not set lighting at boot.

| Task | Command |
|---|---|
| Inspect recent errors | `sudo journalctl -u omen-fan.service -n 30 --no-pager` |
| Return to firmware until the next start | `sudo systemctl stop omen-fan.service` |
| Resume monitoring | `sudo systemctl start omen-fan.service` |
| Stop and disable startup | `sudo systemctl disable --now omen-fan.service` |

### Try cooling in the foreground

Stop the service first if enabled. Run one command at a time. Ctrl-C releases the override.

```sh
sudo omenctl status
sudo omenctl quiet 300
sudo omenctl fan rear 60 3
```

The first test runs adaptive control for five minutes. The second requests 60% rear duty for three seconds. Check the range reported by `status` first. A pulse accepts 35–100% for 1–30 seconds. Reductions require a temperature below 70°C and cannot exceed five percentage points. At idle a channel can report 0% duty while still spinning. The driver declines a pulse on that channel. An unavailable or busy channel should be left on automatic.

### How quiet mode works

HP firmware handles idle and low speeds. At 70°C on the HP sensor, the service can take over once all four RPM checks pass. To avoid a sudden jump, it normally waits for the CPU and rear fans to reach at least 29% and 47% duty respectively. It hands control back at 60°C or below. See mode changes with `journalctl -u omen-fan.service`.

Every half second the controller takes the higher of the HP reading and the hottest core or package reading minus 3°C. Each fan waits for one second of sustained demand before speeding up and three seconds before slowing down. It then moves one percentage point per second in either direction. A change of direction resets the wait.

At 87°C on HP’s sensor or 90°C on any CPU sensor, increases take effect immediately. The table shows target duty while adaptive control is active. The service cannot smooth changes made by firmware.

| Curve input | CPU duty | Rear duty |
|---|---:|---:|
| ≤83°C | 30% | 48% |
| 84°C | 30% | 49% |
| 85°C | 31% | 51% |
| 86°C | 32% | 54% |
| 87°C | 35% | 59% |
| 88°C | 39% | 66% |
| 89°C | 43% | 72% |

Overrides end at 89°C on the HP sensor, 93°C on a CPU sensor, or a change in thermal throttle counters. A zero CPU temperature reading returns control to firmware while monitoring continues. The kernel checks all four tachometers and releases the override on close, suspend or two seconds without renewal. These safeguards depend on a working kernel. Monitor temperatures under your own workload.

## Case lighting

```sh
omenctl rgb status
sudo omenctl rgb bar solid 0077FF 25
sudo omenctl rgb fan breathe FF5500 50
sudo omenctl rgb all cycle
sudo omenctl rgb all off
```

Choose `all`, `front`, `bar`, `fan` or `cpu`. The effects `solid`, `breathe` and `blink` take a six-digit RGB colour and brightness of 25, 50, 75 or 100. The effects `off` and `cycle` take no extra arguments. The [TracerLED protocol](https://github.com/leogeal/omen-led#protocol) cannot confirm the visible result. Zone names follow [OpenRGB’s OMEN mapping](https://gitlab.com/CalcProgrammer1/OpenRGB/-/tree/master/Controllers/HPOmen30LController).

## RAM lighting

Close other RGB software. Use the adapter listed by `omenctl detect` and a known ENE lighting address. If the userspace interface is missing, run `sudo modprobe i2c-dev`. A detected SMBus adapter alone does not establish RAM compatibility.

The default is bus 0, address `0x77`. For a different known endpoint, place both options before the command, for example `sudo omenctl ram --bus 1 --address 0x71 status`. Addresses `0x70`–`0x77` are accepted. The tool does not scan or remap devices.

On the tested system all four sticks share one address and mirror the same five LED positions. Numbering starts at 1 in controller order. Use one `RRGGBB` colour or exactly one per LED. Reduce the RGB values to dim a colour, for example `000020` for dim blue.

| Command | Result |
|---|---|
| `sudo omenctl ram status` | Read the mode, LED count, speed and stored colours |
| `sudo omenctl ram solid 101010` | Dim white |
| `sudo omenctl ram solid FF0000 FFA500 FFFF00 00FF00 0000FF` | Five colours in order |
| `sudo omenctl ram led 3 400040` | Select static mode and change only position 3 |
| `sudo omenctl ram breathe 002244 --speed 2` | Fade blue in and out |
| `sudo omenctl ram chase 440000 220000 110000 000000 000000 --speed 4` | Chase a fading red pattern |
| `sudo omenctl ram cycle` | Cycle through the spectrum |
| `sudo omenctl ram rainbow` | Show a rainbow |
| `sudo omenctl ram wave` | Run a spectrum wave |
| `sudo omenctl ram off` | Turn off the LEDs and keep the palette |

Animations accept `--speed 1` (slowest) through `--speed 5` (fastest). Omit it to preserve the previous setting. The controller runs animations independently. Changes are verified by register readback and applied without a flash save. See [OpenRGB’s ENE controller layouts](https://gitlab.com/CalcProgrammer1/OpenRGB/-/tree/master/Controllers/ENESMBusController).

## Remove

If you installed fan support, run `sudo make uninstall-fans` first. This stops and disables the service, unloads the driver and removes its DKMS registration. Run `sudo make uninstall` to remove the CLI.
