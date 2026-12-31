# omenctl

A Linux command-line tool for HP OMEN desktop cooling, TracerLED case lighting and ENE RGB memory. Each feature works independently. **Lighting needs only the CLI.** Fan control requires a matching board and BIOS, a kernel module and, for automatic startup, systemd.

## Supported hardware

| Feature | Requirements | Verified on hardware |
|---|---|---|
| Fan speeds and control | HP `OMEN 30L Desktop GT13-1xxx`, board `886C`, BIOS `F.10`. The driver checks all four identifiers, including vendor `HP`. | Core i7-11700K, Ubuntu 24.04 x86-64, Linux 6.8 |
| Adaptive cooling | Same board, Intel `coretemp` with eight cores and one package reporting 100°C critical temperature, thermal counters for 16 logical CPUs | CPU, rear and front fan control with power-triggered pump control |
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

Upgrade the CLI and driver together. For a previous driver version, stop `omen-fan` and unload `omen886c` while idle before installing the new module. The telemetry format has changed.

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

Expect `active (running)`. At idle, `Firmware cooling, monitoring` is normal. Under load, `Adaptive fan curve` means the driver controls the CPU, rear and front fans. Run `sudo omenctl status` to see the pump duty and ownership. The service loads the module at startup and monitors cooling even when no override is active. It does not set lighting at boot.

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

HP firmware handles idle. Every half second the controller estimates CPU package power from Intel RAPL energy readings. At 140 W it starts increasing airflow even if the HP temperature sensor is still cool. If RAPL is unavailable, the controller falls back to temperature. The driver monitors all four tachometers, allowing ten seconds for fan spin-up and nine seconds for the assisted pump to reach 2,300 RPM (22 seconds under firmware).

When package power triggers a takeover, the pump starts at least at 46% duty and rises six percentage points per half second to 100%. The driver never commands a reduction. It holds the pump at full duty until the fan override ends, including during cooldown. A temperature-only takeover leaves the pump with firmware. The pump has no manual speed command.

With the default fan-only settings, the power estimate sets minimum fan duties. The temperature controller can ask for more cooling.

| Package power | CPU | Rear | Front |
| --- | ---: | ---: | ---: |
| 140–164 W | 39% | 68% | 32% |
| 165–180 W | 43% | 72% | 40% |
| Over 180 W for two samples | 60% | 90% | 40% |

At 165–175 W, the CPU and rear minimums drop to 39% and 68% when the pump reports 2,900–3,300 RPM and both temperature readings stay below 81°C.

At 80–85°C the proportional–integral controller targets 81°C using the hotter of the HP and CPU readings. Under sustained load it avoids steady speeds near the measured 39 Hz hum at 2,300 RPM. During a boost the CPU, rear and front fans can climb by up to three, four and one duty points per half second. Above 85°C emergency cooling takes priority and can jump to at least 51% CPU and 80% rear. The default profile leaves CPU power limits unchanged. Neither profile guarantees a temperature ceiling.

At 89°C on the HP sensor, 93°C on the CPU or a sensor fault, the service releases control and keeps monitoring. It waits ten seconds before retrying. A changed throttle counter keeps the override disabled until service restart. Check `journalctl -u omen-fan` before restarting. The driver also releases on close, suspend or two seconds without renewal.

### Optional adaptive power on the i7-11700K

This service option requires Intel RAPL package 0 with a 170 W long-term limit, a 55,967,744 µs window and a 250 W boost limit. Use it only with that configuration and no other power controller. If the readings differ, the service logs a warning and continues with fan control alone.

```sh
sudo install -Dm644 packaging/adaptive-power.conf /etc/systemd/system/omen-fan.service.d/adaptive-power.conf
sudo systemctl daemon-reload
sudo systemctl restart omen-fan
```

Under load the service shortens the long-term averaging window to about seven seconds. Short boosts remain available. Once the pump reaches 2,900–3,300 RPM, the CPU and rear fans can hold 39% and 68% while the intake targets 40% from 140 W. The temperature controller targets 82°C. Sustained heat lowers the long-term limit toward 150 W. When cool and near the power limit, the controller adds 1 W every ten seconds up to 195 W. It never writes the boost limit.

During a cold boost, the CPU and rear fans continue ramping by up to two and three duty points per half second through brief 86–88°C CPU readings if the HP sensor is below 75°C and the pump reports at least 1,400 RPM. The driver’s emergency release thresholds remain in force.

The service restores the original long-term settings at idle, on a cooling fault or when stopped. To disable adaptive power, stop the service before removing the override.

```sh
sudo systemctl stop omen-fan
sudo rm /etc/systemd/system/omen-fan.service.d/adaptive-power.conf
sudo systemctl daemon-reload
sudo systemctl start omen-fan
```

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
