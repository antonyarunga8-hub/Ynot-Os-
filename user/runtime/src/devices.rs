//! Safe access to the devices that `init` holds handles for.

use crate::{Handle, receive, send};
use ynot_abi::Error;
use ynot_abi::devices::{DiskRequest, KeyEvent, MouseEvent, SECTOR_SIZE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceError {
    /// There is no such device, or its driver stopped.
    Absent,
    /// The device refused the request, or answered with something else.
    Failed,
}

impl From<Error> for DeviceError {
    fn from(error: Error) -> Self {
        match error {
            Error::Closed => Self::Absent,
            _ => Self::Failed,
        }
    }
}

/// Waits for a key to be pressed or released.
pub fn read_key(keyboard: Handle) -> Result<KeyEvent, DeviceError> {
    let mut buffer = [0; 8];
    KeyEvent::decode(receive(keyboard, &mut buffer)?).ok_or(DeviceError::Failed)
}

/// Waits for the mouse to do something.
pub fn read_mouse(mouse: Handle) -> Result<MouseEvent, DeviceError> {
    let mut buffer = [0; 8];
    MouseEvent::decode(receive(mouse, &mut buffer)?).ok_or(DeviceError::Failed)
}

/// Number of sectors.
pub fn disk_capacity(disk: Handle) -> Result<u64, DeviceError> {
    let mut answer = [0; 8];
    send(disk, &DiskRequest::Capacity.encode())?;
    match receive(disk, &mut answer)?.len() {
        8 => Ok(u64::from_le_bytes(answer)),
        _ => Err(DeviceError::Failed),
    }
}

/// Fills `buffer`, which must hold a whole number of sectors.
pub fn read_disk(disk: Handle, sector: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
    let count = u8::try_from(buffer.len() / SECTOR_SIZE).map_err(|_| DeviceError::Failed)?;
    send(disk, &DiskRequest::Read { sector, count }.encode())?;
    let length = buffer.len();
    if receive(disk, buffer)?.len() == length {
        Ok(())
    } else {
        Err(DeviceError::Failed)
    }
}
