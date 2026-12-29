//! Finds PCI devices by walking buses and bridges.

use alloc::vec::Vec;
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address {
    pub bus: u8,
    /// 0 to 31.
    pub device: u8,
    /// 0 to 7.
    pub function: u8,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (bus, device, function) = (self.bus, self.device, self.function);
        write!(f, "{bus:02x}:{device:02x}.{function}")
    }
}

pub trait ConfigSpace {
    /// Reads an aligned register. A missing device reads as all ones.
    fn read(&self, address: Address, offset: u8) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub address: Address,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
}

impl Function {
    /// A short name for common kinds of device.
    pub fn kind(&self) -> &'static str {
        match (self.class, self.subclass) {
            (0x01, 0x01) => "IDE storage",
            (0x01, 0x06) => "SATA storage",
            (0x01, 0x08) => "NVMe storage",
            (0x01, _) => "storage",
            (0x02, _) => "network",
            (0x03, _) => "display",
            (0x04, _) => "multimedia",
            (0x06, 0x00) => "host bridge",
            (0x06, 0x01) => "ISA bridge",
            (0x06, 0x04) => "PCI bridge",
            (0x06, _) => "bridge",
            (0x0C, 0x03) => "USB controller",
            (0x0C, 0x05) => "SMBus controller",
            _ => "other",
        }
    }
}

const NO_VENDOR: u16 = 0xFFFF;
const MULTIFUNCTION: u8 = 0x80;
const BRIDGE_HEADER: u8 = 1;

/// Every function that can be reached from bus 0.
pub fn scan(space: &impl ConfigSpace) -> Vec<Function> {
    let mut found = Vec::new();
    // Each bus is visited once, so bridges that point back cannot loop.
    let mut seen = [false; 256];
    let mut waiting = Vec::from([0u8]);
    // A host bridge with several functions has a root bus for each.
    let root = Address {
        bus: 0,
        device: 0,
        function: 0,
    };
    if header_type(space, root) & MULTIFUNCTION != 0 {
        for function in 1..8 {
            let host = Address { function, ..root };
            if space.read(host, 0) as u16 != NO_VENDOR && class(space, host) == (6, 0) {
                waiting.push(function);
            }
        }
    }
    while let Some(bus) = waiting.pop() {
        if core::mem::replace(&mut seen[bus as usize], true) {
            continue;
        }
        for device in 0..32 {
            for function in 0..8 {
                let address = Address {
                    bus,
                    device,
                    function,
                };
                let identity = space.read(address, 0);
                if identity as u16 == NO_VENDOR {
                    // Function 0 must exist if any other does.
                    if function == 0 {
                        break;
                    }
                    continue;
                }
                let (class, subclass) = class(space, address);
                found.push(Function {
                    address,
                    vendor: identity as u16,
                    device: (identity >> 16) as u16,
                    class,
                    subclass,
                });
                let header = header_type(space, address);
                if header & !MULTIFUNCTION == BRIDGE_HEADER {
                    waiting.push((space.read(address, 0x18) >> 8) as u8);
                }
                if function == 0 && header & MULTIFUNCTION == 0 {
                    break;
                }
            }
        }
    }
    found.sort_by_key(|f| f.address);
    found
}

fn class(space: &impl ConfigSpace, address: Address) -> (u8, u8) {
    let register = space.read(address, 8);
    ((register >> 24) as u8, (register >> 16) as u8)
}

fn header_type(space: &impl ConfigSpace, address: Address) -> u8 {
    (space.read(address, 0x0C) >> 16) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Simulated(HashMap<(u8, u8, u8), [u32; 16]>);

    impl ConfigSpace for Simulated {
        fn read(&self, a: Address, offset: u8) -> u32 {
            assert!(a.device < 32 && a.function < 8 && offset.is_multiple_of(4));
            let device = self.0.get(&(a.bus, a.device, a.function));
            device.map_or(u32::MAX, |registers| registers[offset as usize / 4])
        }
    }

    impl Simulated {
        fn add(&mut self, at: (u8, u8, u8), class: u16, header: u8) -> &mut [u32; 16] {
            let mut registers = [0; 16];
            registers[0] = 0x1234_8086;
            registers[2] = (class as u32) << 16;
            registers[3] = (header as u32) << 16;
            self.0.insert(at, registers);
            self.0.get_mut(&at).unwrap()
        }

        fn bridge(&mut self, at: (u8, u8, u8), secondary: u8) {
            self.add(at, 0x0604, BRIDGE_HEADER)[6] = (secondary as u32) << 8;
        }

        fn found(&self) -> Vec<String> {
            scan(self).iter().map(|f| f.address.to_string()).collect()
        }
    }

    #[test]
    fn follows_bridges_and_functions() {
        let mut s = Simulated::default();
        s.add((0, 0, 0), 0x0600, 0);
        s.bridge((0, 3, 0), 5);
        s.add((5, 0, 0), 0x0108, 0);
        s.add((0, 31, 0), 0x0601, MULTIFUNCTION);
        s.add((0, 31, 2), 0x0106, 0);
        // Not marked as multifunction, so the second function is a ghost.
        s.add((0, 4, 0), 0x0200, 0);
        s.add((0, 4, 1), 0x0200, 0);
        // No bridge leads here.
        s.add((9, 0, 0), 0x0200, 0);
        assert_eq!(
            s.found(),
            [
                "00:00.0", "00:03.0", "00:04.0", "00:1f.0", "00:1f.2", "05:00.0"
            ]
        );
        let nvme = scan(&s)[5];
        assert_eq!((nvme.kind(), nvme.vendor), ("NVMe storage", 0x8086));
        assert_eq!(nvme.device, 0x1234);
    }

    #[test]
    fn bridges_in_a_circle_do_not_loop() {
        let mut s = Simulated::default();
        s.bridge((0, 1, 0), 1);
        s.bridge((1, 0, 0), 0);
        s.bridge((1, 1, 0), 1);
        assert_eq!(s.found(), ["00:01.0", "01:00.0", "01:01.0"]);
    }

    #[test]
    fn scans_every_root_bus() {
        let mut s = Simulated::default();
        s.add((0, 0, 0), 0x0600, MULTIFUNCTION);
        s.add((0, 0, 2), 0x0600, 0);
        s.add((2, 7, 0), 0x0300, 0);
        assert_eq!(s.found(), ["00:00.0", "00:00.2", "02:07.0"]);
    }

    #[test]
    fn an_empty_bus_has_no_devices() {
        assert!(scan(&Simulated::default()).is_empty());
    }
}
