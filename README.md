# omenctl

For Omen’s HP 886C, BIOS F.10, Linux x86-64. Run from ~/work/personal/omenctl.

    ./omen status
    systemctl status omen-fan.service
    ./omen rgb all off
    ./omen rgb bar solid 0077FF 25
    ./omen ram status
    ./omen ram off
    ./omen ram rainbow

Omen runs `omen-fan.service` at boot. The service loads the signed DKMS driver and runs `/usr/local/bin/omenctl quiet continuous`. Systemd checks its heartbeat and retries 15 seconds after an exit. Firmware controls the fans during recovery. Use `sudo systemctl stop omen-fan` to return to firmware and `sudo systemctl start omen-fan` to resume. Stopping the service leaves the module available for telemetry.

The service uses installed copies of the binary and driver. Editing this directory does not change the running controller. DKMS sources are in /usr/src/omen886c-0.1.0. Unit and DKMS configuration are in packaging/.

## Cooling

With the service stopped, run `./omen quiet 300` for five minutes of adaptive cooling. Duration is 1–86400 seconds. The command stays in the foreground. Ctrl-C returns both fans to firmware control. The front fan and pump always stay on firmware control.

At idle the service keeps the watchdog alive while firmware controls cooling. At 70°C on HP’s sensor it requests the adaptive curve if the driver permits it. The service releases both fans at 60°C or below. Check the current mode with `systemctl status omen-fan`.

The curve uses the higher of HP’s CPU temperature and the hottest Linux core or package reading minus 3°C. It samples every half second. Duty increases immediately. Every three seconds it can drop by one CPU point and two rear points.

| Input °C | CPU % | Rear % |
|---|---:|---:|
| ≤83 | 30 | 48 |
| 84 | 30 | 49 |
| 85 | 31 | 51 |
| 86 | 32 | 54 |
| 87 | 35 | 59 |
| 88 | 39 | 66 |
| 89 | 43 | 72 |

Quiet mode ends at 89°C on HP’s sensor, 93°C on any core or package sensor, or any change to Linux thermal throttle counters. A zero CPU reading releases the override and keeps the service monitoring until valid readings return. Other sensor errors stop the controller. The driver monitors all four tachometers, requires renewal within two seconds, and releases on close or suspend. These guards depend on a working kernel. Test under your workload before extended use.

### Manual pulses

`./omen fan` controls one CPU or rear fan at a time, 35–100% for 1–30 seconds. Front and pump are read-only. The reported duty can lag by a second. HP ramps down gradually after release. These are temporary overrides, not a persistent curve.

The C driver only matches this model and firmware. It checks all four tachometers, EC temperature and existing control state. A reduction is limited to five percentage points and requires under 70°C throughout. Other requests require under 88°C. A tachometer drop over 10% from baseline, even on another channel, ends the override. These are conservative software limits chosen for testing. A busy error can indicate a safety limit. The driver releases the override on interruption or timeout. This protection depends on a working kernel. Avoid suspend during an override.

Validated CPU and rear increases, timeout, interruption, concurrent write rejection and automatic control readback.

## Lighting

The [TracerLED protocol](https://github.com/leogeal/omen-led#protocol) uses one report per zone. Individual names follow [OpenRGB’s OMEN mapping](https://gitlab.com/CalcProgrammer1/OpenRGB/-/tree/master/Controllers/HPOmen30LController). Only all-off was visually checked. The GPU logo has no supported NVIDIA lighting zone on this card.

### RAM LEDs

Omen’s four G.Skill Trident Z sticks share SMBus 0 at `0x77`. Each has five LED positions. A command changes the same positions on all four sticks. Use `./omen ram off` to turn them off independently of the case lighting.

Run `./omen ram status` to see the controller ID, bus, address, LED count, mode number and stored colours. Mode 0 means the LEDs are off even if colours are still listed.

| Mode | Example | Effect |
|---|---|---|
| 0 | `./omen ram off` | Turn off the LEDs and keep the palette |
| 1 | `./omen ram solid 101010` | Set all LEDs to dim white |
| 1 | `./omen ram solid FF0000 FFA500 FFFF00 00FF00 0000FF` | Set positions 1–5 in controller order |
| 1 | `./omen ram led 3 400040` | Switch to static lighting and change only position 3 |
| 2 | `./omen ram breathe 002244 --speed 2` | Fade blue in and out |
| 4 | `./omen ram cycle` | Cycle through the spectrum |
| 5 | `./omen ram rainbow` | Show a rainbow |
| 9 | `./omen ram chase 440000 220000 110000 000000 000000 --speed 4` | Chase a fading red pattern |
| 11 | `./omen ram wave` | Run a spectrum wave |

**Colours.** Use six hex digits in `RRGGBB` order. Quote a leading hash, as in `'#0077FF'`. For `solid`, `breathe` and `chase`, supply one colour for all positions or exactly one per LED. To dim a colour, reduce its channel values. For example, use `000020` for dim blue and `0000FF` for full blue.

**Speed.** Append `--speed 1` (slowest) through `--speed 5` (fastest) to any animation. Omitting it keeps the previous speed. The controller runs the animation after the command exits. Settings are applied without saving to flash.

**Other ENE memory.** For a known lighting address, use `./omen ram --bus 0 --address 0x71 status` with the actual bus and address. The tool accepts `0x70`–`0x77` and does not scan or remap devices. Close other RGB software before use.

[ENE layouts](https://gitlab.com/CalcProgrammer1/OpenRGB/-/tree/master/Controllers/ENESMBusController) include DIMM_LED-0102 and DIMM_LED-0103 (up to five LEDs) and AUDA0-E6K5-0101 (up to ten). Only DIMM_LED-0103 on Intel I801 was hardware tested. The tool also recognizes PIIX4 SMBus adapters. It checks signatures and array bounds before changing lighting, verifies register readback and attempts rollback on failure.

## Standalone rebuild on Omen

    export PATH="$HOME/.cargo/bin:$PATH" RUSTUP_TOOLCHAIN=1.99.0
    cargo test --offline
    cargo build --release --offline
    k=/lib/modules/$(uname -r)/build
    make -C "$k" M="$PWD/driver" W=1 modules
    sudo "$k/scripts/sign-file" sha256 /var/lib/shim-signed/mok/MOK.{priv,der} driver/omen886c.ko
    ./omen status

Rebuild and sign again after kernel changes. Review driver sources before signing. The ignored status test requires the module loaded and read access to /dev/omen886c.
