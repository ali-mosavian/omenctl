mod bus;
use super::Result;
pub use bus::adapters;
use std::{thread, time::Duration};

const MODE: u16 = 0x8021;
const SPEED: u16 = 0x8022;
const APPLY: u16 = 0x80a0;
#[derive(Clone, Copy, Debug, PartialEq)]
struct Target {
    bus: u16,
    address: u8,
}

fn target(args: &[&str]) -> Result<(Target, usize)> {
    if let ["--bus", n, "--address", a, ..] = args {
        let address =
            u8::from_str_radix(a.strip_prefix("0x").ok_or("use hex address 0x70–0x77")?, 16)?;
        if !(0x70..=0x77).contains(&address) {
            return Err("only RAM LED addresses 0x70–0x77 allowed".into());
        }
        return Ok((
            Target {
                bus: n.parse()?,
                address,
            },
            4,
        ));
    }
    Ok((
        Target {
            bus: 0,
            address: 0x77,
        },
        0,
    ))
}

trait Registers {
    fn get(&self, reg: u16) -> Result<u8>;
    fn set(&self, reg: u16, v: u8) -> Result<()>;
    fn bytes(&self, base: u16, len: u16) -> Result<Vec<u8>> {
        (0..len).map(|i| self.get(base + i)).collect()
    }
}
#[derive(Debug)]
struct Layout {
    name: String,
    base: u16,
    count: u8,
}
fn layout(name: &[u8], count: u8) -> Result<Layout> {
    let id = std::str::from_utf8(name)?.trim_end_matches('\0');
    let (base, max) = match id {
        "DIMM_LED-0102" | "DIMM_LED-0103" => (0x8010, 5),
        "AUDA0-E6K5-0101" => (0x8160, 10),
        _ => return Err(format!("unsupported ENE RAM ID {id:?}").into()),
    };
    if !(1..=max).contains(&count) {
        return Err("LED count outside controller colour bank".into());
    }
    Ok(Layout {
        name: id.into(),
        base,
        count,
    })
}

fn detect(bus: &impl Registers) -> Result<Layout> {
    if bus.bytes(0x1030, 6)? == b"Micron" {
        return Err("unsupported Micron protocol".into());
    }
    let info = layout(&bus.bytes(0x1000, 16)?, bus.get(0x1c02)?)?;
    if bus.get(0x8020)? != 0 {
        return Err("RAM LEDs in direct mode, refusing to interfere".into());
    }
    Ok(info)
}

// ENE stores the green and blue components in reverse order.
fn rbg(s: &str) -> Result<[u8; 3]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err("expected RRGGBB".into());
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16)?.to_be_bytes();
    Ok([r, b, g])
}
const MODES: &[(&str, u8)] = &[
    ("off", 0),
    ("solid", 1),
    ("breathe", 2),
    ("cycle", 4),
    ("rainbow", 5),
    ("chase", 9),
    ("wave", 11),
];

struct Effect {
    mode: u8,
    speed: Option<u8>,
    led: Option<u8>,
    palette: Vec<[u8; 3]>,
}
impl Effect {
    fn parse(args: &[&str]) -> Result<Self> {
        let (args, speed) = match args {
            [cmd @ .., "--speed", s] => {
                let v = s.parse::<u8>().map_err(|_| "expected speed 1–5")?;
                if !(1..=5).contains(&v) {
                    return Err("speed must be 1 (slow) to 5 (fast)".into());
                }
                (cmd, Some(5 - v))
            }
            _ => (args, None),
        };
        let (name, led, palette) = match args {
            ["led", pos, c] => {
                let n = pos.parse::<u8>().map_err(|_| "LED index must start at 1")?;
                if !(1..=10).contains(&n) {
                    return Err(
                        "LED index outside 1–10. Check ram status for the actual count".into(),
                    );
                }
                ("solid", Some(n), vec![rbg(c)?])
            }
            [cmd @ ("solid" | "breathe" | "chase"), colors @ ..]
                if !colors.is_empty() && colors.len() <= 10 =>
            {
                (
                    *cmd,
                    None,
                    colors.iter().map(|s| rbg(s)).collect::<Result<_>>()?,
                )
            }
            [cmd @ ("cycle" | "rainbow" | "wave" | "off")] => (*cmd, None, vec![]),
            _ => return Err("invalid RAM effect or colour arguments".into()),
        };
        let mode = MODES.iter().find(|(n, _)| *n == name).unwrap().1;
        if speed.is_some() && mode < 2 {
            return Err("speed requires an animation".into());
        }
        Ok(Self {
            mode,
            speed,
            led,
            palette,
        })
    }
    fn plan(&self, info: &Layout) -> Result<Vec<(u16, u8)>> {
        let mut changes = vec![];
        if let Some(n) = self.led {
            if n > info.count {
                return Err(format!("LED must be 1–{}", info.count).into());
            }
            let start = info.base + 3 * u16::from(n - 1);
            changes.extend((start..).zip(self.palette[0]));
        } else if !self.palette.is_empty() {
            if self.palette.len() != 1 && self.palette.len() != info.count as usize {
                return Err(format!("provide one colour or {} colours", info.count).into());
            }
            for (i, c) in self
                .palette
                .iter()
                .cycle()
                .take(info.count as usize)
                .enumerate()
            {
                changes.extend((info.base + 3 * i as u16..).zip(*c));
            }
        }
        if let Some(speed) = self.speed {
            changes.push((SPEED, speed))
        }
        changes.push((MODE, self.mode));
        Ok(changes)
    }
}
fn apply(bus: &impl Registers, plan: &[(u16, u8)]) -> Result<()> {
    for &(reg, value) in plan {
        bus.set(reg, value)?;
    }
    bus.set(APPLY, 1)?;
    thread::sleep(Duration::from_millis(100));
    for &(reg, value) in plan {
        if bus.get(reg)? != value {
            return Err(format!("RAM readback failed at {reg:#06x}").into());
        }
    }
    Ok(())
}
fn update(bus: &impl Registers, plan: &[(u16, u8)]) -> Result<()> {
    let old = plan
        .iter()
        .map(|&(reg, _)| Ok((reg, bus.get(reg)?)))
        .collect::<Result<Vec<_>>>()?;
    if let Err(e) = apply(bus, plan) {
        return match apply(bus, &old) {
            Ok(()) => Err(format!("{e}, restored previous settings").into()),
            Err(other) => Err(format!("{e}, rollback failed ({other})").into()),
        };
    }
    Ok(())
}

pub fn run(args: &[&str]) -> Result<()> {
    let (target, offset) = target(args)?;
    let args = &args[offset..];
    if args.is_empty() || args[0].starts_with('-') {
        return Err("expected RAM command, see --help".into());
    }
    let effect = (args != ["status"])
        .then(|| Effect::parse(args))
        .transpose()?;
    let bus = bus::Bus::open(target).map_err(|e| {
        format!(
            "bus {} address {:#04x} — {e}. Check permissions and i2c-dev. Run omenctl detect to list adapters.",
            target.bus, target.address
        )
    })?;
    let info = detect(&bus)?;
    if let Some(effect) = effect {
        let plan = effect.plan(&info)?;
        update(&bus, &plan)?;
    }
    let bytes = bus.bytes(info.base, 3 * u16::from(info.count))?;
    let colors = bytes
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| format!("{:02X}{:02X}{:02X}", c[0], c[2], c[1]))
        .collect::<Vec<_>>()
        .join(" ");
    let mode = bus.get(MODE)?;
    let name = MODES
        .iter()
        .find(|(_, id)| *id == mode)
        .map_or("unknown", |(name, _)| *name);
    let speed = 5u8
        .checked_sub(bus.get(SPEED)?)
        .filter(|v| *v != 0)
        .map_or_else(|| "unknown".into(), |v| v.to_string());
    println!(
        "{} · bus {} · {:#04x} · {} LEDs",
        info.name, target.bus, target.address, info.count
    );
    println!("Mode {name} ({mode}) · stored speed {speed}/5 · palette {colors}");
    if args == ["status"] {
        println!(
            "LED indices 1–{}. Choose one colour or {}. Animation speeds 1–5.",
            info.count, info.count
        );
        println!(
            "Available commands include {}. See omenctl ram --help.",
            MODES.iter().map(|m| m.0).collect::<Vec<_>>().join(", ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::BTreeMap,
    };
    fn changes(info: &Layout, args: &[&str]) -> Result<Vec<(u16, u8)>> {
        Effect::parse(args)?.plan(info)
    }
    fn omen() -> Layout {
        layout(b"DIMM_LED-0103\0\0\0", 5).unwrap()
    }
    #[test]
    fn refuse_non_lighting_addresses() {
        for bad in ["0x50", "0x69", "0x78", "0x100", "77"] {
            assert!(target(&["--bus", "0", "--address", bad]).is_err());
        }
        assert_eq!(
            target(&["--bus", "2", "--address", "0x71", "status"]).unwrap(),
            (
                Target {
                    bus: 2,
                    address: 0x71
                },
                4
            )
        );
    }
    #[test]
    fn reject_unknown_or_oversized_layouts() {
        for (id, n) in [
            ("AUMA0-E6K5-0106", 5),
            ("DIMM_LED-0103", 6),
            ("DIMM_LED-0102", 0),
            ("AUDA0-E6K5-0101", 11),
        ] {
            assert!(layout(id.as_bytes(), n).is_err())
        }
    }
    #[test]
    fn second_generation_last_led_uses_its_own_bank() {
        let layout = layout(b"AUDA0-E6K5-0101", 10).unwrap();
        assert_eq!(
            changes(&layout, &["led", "10", "123456"]).unwrap(),
            [(0x817b, 0x12), (0x817c, 0x56), (0x817d, 0x34), (MODE, 1)]
        );
    }
    #[test]
    fn reject_bad_positions_colors_and_speeds() {
        for args in [
            &["solid", "abcdef", "fedcba"],
            &["led", "6", "000000"],
            &["led", "0", "123456"],
            &["rainbow", "--speed", "0"],
            &["cycle", "--speed", "6"],
            &["off", "--speed", "2"],
            &["led", "2", "é0000"],
        ] {
            assert!(changes(&omen(), args).is_err())
        }
    }
    #[test]
    fn five_led_palette_and_hardware_animation() {
        let plan = changes(
            &omen(),
            &[
                "chase", "123456", "000000", "010203", "000000", "ffffff", "--speed", "1",
            ],
        )
        .unwrap();
        assert_eq!(plan.len(), 17);
        assert_eq!(plan[1], (0x8011, 0x56));
        assert_eq!(plan[8], (0x8018, 2));
        assert_eq!(&plan[14..], &[(0x801e, 255), (SPEED, 4), (MODE, 9)]);
        assert_eq!(changes(&omen(), &["rainbow"]).unwrap(), [(MODE, 5)]);
    }
    struct FailOnce(RefCell<BTreeMap<u16, u8>>, Cell<bool>);
    impl Registers for FailOnce {
        fn get(&self, reg: u16) -> Result<u8> {
            Ok(*self.0.borrow().get(&reg).unwrap_or(&0))
        }
        fn set(&self, reg: u16, v: u8) -> Result<()> {
            if reg == 0x8011 && self.1.replace(false) {
                return Err("bus error".into());
            }
            self.0.borrow_mut().insert(reg, v);
            Ok(())
        }
    }
    #[test]
    fn interrupted_palette_restores_previous_color_and_mode() {
        let fake = FailOnce(
            RefCell::new(BTreeMap::from([(0x8010, 255)])),
            Cell::new(true),
        );
        let plan = changes(&omen(), &["solid", "112233"]).unwrap();
        assert!(update(&fake, &plan).is_err());
        assert_eq!(fake.get(0x8010).unwrap(), 255);
        assert_eq!(fake.get(MODE).unwrap(), 0);
        assert_eq!(fake.get(APPLY).unwrap(), 1);
    }
}
