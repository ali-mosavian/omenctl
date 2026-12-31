use super::Result;
use super::Target;
use std::{
    fs::{self, File},
    io,
    os::fd::AsRawFd,
};

#[repr(C)]
struct Transfer {
    read: u8,
    command: u8,
    size: u32,
    data: *mut u16,
}
unsafe extern "C" {
    fn ioctl(fd: i32, request: usize, ...) -> i32;
}
fn check(rc: i32) -> io::Result<()> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn transfer(file: &File, read: bool, command: u8, size: u32, value: u16) -> io::Result<u8> {
    let mut data = [0u16; 18];
    data[0] = value;
    let mut x = Transfer {
        read: read.into(),
        command,
        size,
        data: data.as_mut_ptr(),
    };
    // Linux I2C_SMBUS copies the data union synchronously.
    check(unsafe { ioctl(file.as_raw_fd(), 0x720, &mut x) })?;
    Ok(data[0] as u8)
}
fn read(file: &File, reg: u16) -> io::Result<u8> {
    transfer(file, false, 0, 3, reg.to_be())?;
    transfer(file, true, 0x81, 2, 0)
}
fn supported(name: &str) -> bool {
    [
        "SMBus I801 adapter at ",
        "SMBus PIIX4 adapter port ",
        "SMBus PIIX4 adapter at ",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

pub fn adapters() {
    let mut found = false;
    println!("RAM lighting — host adapters only, no address scan");
    for entry in fs::read_dir("/sys/bus/i2c/devices")
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let Some(n) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("i2c-"))
            .and_then(|s| s.parse::<u16>().ok())
        else {
            continue;
        };
        let Ok(name) = fs::read_to_string(path.join("name")) else {
            continue;
        };
        if !supported(&name) {
            continue;
        }
        found = true;
        println!("  Bus {n} · {}", name.trim());
        if std::path::Path::new(&format!("/dev/i2c-{n}")).exists() {
            println!(
                "  If ENE RAM is known at 0x77, confirm with sudo omenctl ram --bus {n} --address 0x77 status"
            );
        } else {
            println!("  Load the userspace interface with sudo modprobe i2c-dev.");
        }
    }
    if !found {
        println!("  No supported Intel I801 or PIIX4 SMBus adapter found.")
    }
}

pub struct Bus(File);

impl Bus {
    pub fn open(target: Target) -> Result<Self> {
        let bus = target.bus;
        let name = fs::read_to_string(format!("/sys/bus/i2c/devices/i2c-{bus}/name"))?;
        if !supported(&name) {
            return Err("unsupported host SMBus".into());
        }
        let file = File::options()
            .read(true)
            .write(true)
            .open(format!("/dev/i2c-{bus}"))?;
        file.try_lock()?;
        check(unsafe { ioctl(file.as_raw_fd(), 0x703, target.address as usize) })?;
        for i in 0..16 {
            if transfer(&file, true, 0xa0 + i, 2, 0)? != i {
                return Err("ENE signature mismatch".into());
            }
        }
        Ok(Self(file))
    }
}
impl super::Registers for Bus {
    fn get(&self, reg: u16) -> Result<u8> {
        Ok(read(&self.0, reg)?)
    }
    fn set(&self, reg: u16, v: u8) -> Result<()> {
        transfer(&self.0, false, 0, 3, reg.to_be())?;
        transfer(&self.0, false, 1, 2, v.into())?;
        Ok(())
    }
}
