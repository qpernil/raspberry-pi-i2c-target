use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::raw::{c_int, c_ulong};

pub fn select_target(bus: &File, address: u16) -> io::Result<()> {
    const I2C_SLAVE: c_ulong = 0x0703;
    extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }
    // SAFETY: the borrowed bus remains open and I2C_SLAVE takes a scalar address.
    if unsafe { ioctl(bus.as_raw_fd(), I2C_SLAVE, c_ulong::from(address)) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
