# omenctl

omenctl is a Linux tool for HP OMEN desktops. Its goal is **quiet, steady cooling that lets the CPU deliver its full performance**.

## Cooling goals

- **Preserve CPU performance.** The default controller leaves CPU power limits and boost settings unchanged. It uses rising package power to start cooling before heat builds up.
- **Keep noise low.** The controller coordinates the pump and all three fans to keep temperatures in check at the lowest practical fan speeds.
- **Avoid sudden changes.** The fans ramp up and down gradually. Filtering brief temperature spikes helps keep fan speeds steady between bursts of work.

Thermal safety comes first. The controller can accelerate the fans quickly or return control to firmware for safety. [Adaptive power](#optional-adaptive-power-on-the-i7-11700k) is an opt-in mode that can reduce sustained CPU power as temperatures rise, reducing the need for higher fan speeds.

Cooling requires a matching board and BIOS, a kernel module and, for automatic startup, systemd. The CLI also controls TracerLED case lighting and ENE RGB memory independently of cooling.

[Install the CLI](#install-the-cli) · [Set up cooling at boot](#optional-fan-driver-and-boot-service) · [How cooling works](#how-cooling-works) · [Adaptive power](#optional-adaptive-power-on-the-i7-11700k) · [Case lighting](#case-lighting) · [RAM lighting](#ram-lighting)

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
| `sudo omenctl status` | HP controller temperature, RPM, actual duty, control mode and allowed pulse ranges. Requires the fan driver |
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

Expect `active (running)`. The service loads the driver and monitors cooling. It leaves lighting unchanged. The default installation leaves CPU power limits unchanged too.

`sudo omenctl status` shows the HP sensor temperature followed by each channel’s RPM, actual duty and control mode. **`auto` means HP firmware owns that channel. `manual` means an override is active**, including one issued by the automatic quiet controller. Check the pump separately because it can stay on `auto` while the three fans are on `manual`.

| Task | Command |
|---|---|
| Inspect recent errors | `sudo journalctl -u omen-fan.service -n 30 --no-pager` |
| Return to firmware until the next start | `sudo systemctl stop omen-fan.service` |
| Resume monitoring | `sudo systemctl start omen-fan.service` |
| Stop and disable startup | `sudo systemctl disable --now omen-fan.service` |

### Try cooling in the foreground

Stop the service first if enabled. Run one command at a time. Foreground quiet mode accepts 1–86,400 seconds and leaves CPU power limits alone. Ctrl-C releases the quiet override.

```sh
sudo omenctl status
sudo omenctl quiet 300
sudo omenctl fan rear 60 3
```

The first test runs adaptive control for five minutes. The second requests 60% rear duty for three seconds. Only `cpu` and `rear` accept manual pulses. Check the range reported by `status` first. A pulse accepts 35–100% for 1–30 seconds. Reductions require a temperature below 70°C and cannot exceed five percentage points. At idle a channel can report 0% duty while still spinning. The driver declines a pulse on that channel. An unavailable or busy channel should be left on automatic.

## How cooling works

HP firmware runs the fans and pump at idle. Under load, the Rust service samples the hardware every 500 ms. Package power tells it when work starts. Temperature tells it whether the cooling is keeping up.

```text
Intel RAPL energy ──► package watts ──► early start and fan minimums ─┐
                                                                    │
CPU package + cores ─┐                                              ▼
                     ├─► hottest reading ─► PI correction ─► fan ramp limits
HP sensor ───────────┘         │                                    │
                               │                                    ▼
                               │                         omen886c kernel driver
                               │                          ├─ CPU, rear, front
                               │                          └─ pump if eligible
                               ▼
                     Optional power controller ─► Intel sustained limit (PL1)
```

### From idle to sustained load

1. **Start early.** The service estimates watts from the change in Intel RAPL package energy. At 140 W it can take control before the HP sensor warms up. The temperature path requires both an HP reading of at least 70°C and a hottest CPU reading of at least 60°C. This path also works without RAPL.
2. **Bring up the pump.** Only a power-triggered takeover can start pump control. The driver checks firmware ownership and duty first. It starts at the current duty plus six percentage points, with a 46% minimum and 100% maximum. Each renewal adds six points. At an HP reading of 80°C or higher it goes straight to 100%. The pump stays at full duty through cooldown until the override ends.
3. **Set airflow.** The CPU and rear fans use the higher of the power minimum and temperature demand. The front intake has its own ramp. It changes by at most one duty point per update.
4. **Cool down.** When work ends, fan duty steps down gradually. The service normally hands control back after both temperature readings stay at or below 60°C for seven samples, about 3.5 seconds. It can release sooner if the pump slows or a short burst ends before the fans spin up.

### Why fan speeds change gradually

The [proportional–integral (PI) controller](src/curve/ramp.rs) uses the hottest of the CPU package, eight cores and HP sensor. In the 80–85°C band, the proportional term reacts to temperature error smoothed over about four seconds. The integral term corrects a persistent error. Both act on a starting point of 39% CPU and 68% rear duty. Outside that band the controller uses fixed temperature targets and resets the accumulated correction after cooldown.

The default target is 81°C. During ordinary temperature corrections, speed increases take about a second per duty point. Reductions require a longer stretch of lower demand and then step down about every four seconds. Startup, cooldown and urgent cooling use separate rates. The microphone was used for calibration only. The service needs no microphone.

| Default package power | CPU minimum | Rear minimum | Front target |
|---|---:|---:|---:|
| 140–164 W | 39% | 68% | At least 32% |
| 165–180 W | 43% | 72% | 40% |
| Above 180 W for two samples | 60% | 90% | 40% |

At 165–175 W, a pump speed of 2,900–3,300 RPM and temperatures below 81°C lower the CPU and rear minimums to 39% and 68%. The front target rises to 40% at 82°C. Duty is a control percentage. Actual RPM varies by channel.

### When firmware takes over

Use `systemctl status omen-fan` for the controller state and `sudo journalctl -u omen-fan -n 30` to see what happened before a handoff.

| Service status | Meaning |
|---|---|
| `Firmware cooling, monitoring` | Normal at idle. The service is still sampling. |
| `Adaptive fan curve` | The service is commanding all three fans. Check pump ownership with `sudo omenctl status`. |
| `Waiting for valid CPU sensor readings` | A CPU sensor returned zero. The service releases control and checks again on the next cycle. |
| `Cooling guard, monitoring` | A safety check or device operation failed. Check the preceding log entry. The service waits ten seconds before retrying control. |
| `Fan control unavailable, monitoring` | The service has no active override and the last sample did not show all channels restored. This can appear briefly during handoff. |

Above 85°C the default controller prioritizes cooling and can jump to at least 51% CPU and 80% rear duty. **An HP reading of 89°C or a CPU reading of 93°C releases the override.** A change in the CPU thermal throttle counters blocks further takeovers until the service restarts. Investigate the cause before restarting.

The [kernel watchdog](driver/curve.h) checks the HP sensor, fan and pump RPM, pump ownership and controller heartbeat about every 100 ms. It allows ten seconds for fan spin-up and nine seconds for an assisted pump to reach 2,300 RPM (22 seconds under firmware). It releases control on a failed check, suspend, device close or two seconds without renewal. These safeguards apply with either profile. Temperature targets are not hard ceilings.

### Optional adaptive power on the i7-11700K

Enable this systemd drop-in to trade some sustained CPU power for lower fan speeds. It applies only to the continuous service. The [power controller](src/curve/budget.rs) runs alongside the fan controller and uses the same temperature readings.

This service option requires Intel RAPL package 0 with a 170 W long-term limit, a 55,967,744 µs window and a 250 W boost limit. Use it only with that configuration and no other power controller. If the readings differ, the service logs a warning and continues with fan control alone.

```sh
sudo install -Dm644 packaging/adaptive-power.conf /etc/systemd/system/omen-fan.service.d/adaptive-power.conf
sudo systemctl daemon-reload
sudo systemctl restart omen-fan
```

The service checks the settings when it first tries to manage power. It shortens the sustained limit’s averaging window from about 56 seconds to seven. This lets the CPU respond sooner to a lower limit. The 250 W short-term limit (PL2) stays unchanged, but boosts can end sooner.

| Condition | Controller response |
|---|---|
| Active power management at 140 W or more | Ramp the intake toward 40%. With the pump at 2,900–3,300 RPM, use 39% CPU and 68% rear minimums and an 82°C fan target. |
| Smoothed temperature at least 0.7°C above 82°C | Reduce PL1 by 1–2 W after six qualifying samples. |
| Temperature at least 86°C | Accelerate reductions to 3 W after two hot samples, down to 150 W. |
| Smoothed temperature below 81°C, current reading at most 82°C, draw within 5 W of the limit or higher, pump at 2,900–3,300 RPM | Add 1 W after ten continuous seconds of headroom, up to 195 W. |

To verify the live settings, read the files below at idle and again during a sustained CPU load. The first two values are PL1 in microwatts and its averaging window in microseconds. The third is PL2 in microwatts.

```sh
rapl=/sys/class/powercap/intel-rapl:0
cat "$rapl/constraint_0_power_limit_uw" "$rapl/constraint_0_time_window_us" "$rapl/constraint_1_power_limit_uw"
```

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

If you enabled [adaptive power](#optional-adaptive-power-on-the-i7-11700k), follow its disable steps first. If you installed fan support, run `sudo make uninstall-fans` first. This stops and disables the service, unloads the driver and removes its DKMS registration. Run `sudo make uninstall` to remove the CLI.
