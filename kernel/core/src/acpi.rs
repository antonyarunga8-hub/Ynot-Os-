//! The parts of ACPI that need no interpreter: finding tables, and the one that
//! describes processors and interrupt controllers.
//!
//! Firmware tables are treated as hostile; no input may cause a panic.

use alloc::vec;
use alloc::vec::Vec;

const HEADER: usize = 36;
/// Far more than real tables need.
const MAX_TABLE_BYTES: usize = 256 << 10;
const MAX_TABLES: usize = 128;

pub trait PhysicalMemory {
    /// Fills `buffer`. Returns `None` if any of it is not firmware memory.
    fn read(&self, address: u64, buffer: &mut [u8]) -> Option<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcpiError {
    /// The address is not in memory that firmware marked as its own.
    BadAddress,
    BadSignature,
    BadLength,
    BadChecksum,
    /// Before ACPI 2.0.
    TooOld,
}

pub struct Table {
    pub signature: [u8; 4],
    /// The whole table, including its header.
    data: Vec<u8>,
}

pub struct Tables {
    pub list: Vec<Table>,
    /// Tables that were damaged or could not be read.
    pub rejected: usize,
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*data.get(offset..)?.first_chunk()?))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*data.get(offset..)?.first_chunk()?))
}

/// All bytes of a valid structure add up to zero.
fn checked(data: &[u8]) -> Result<(), AcpiError> {
    match data.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) {
        0 => Ok(()),
        _ => Err(AcpiError::BadChecksum),
    }
}

fn read_table(memory: &impl PhysicalMemory, address: u64) -> Result<Table, AcpiError> {
    let mut header = [0; HEADER];
    memory
        .read(address, &mut header)
        .ok_or(AcpiError::BadAddress)?;
    let length = u32_at(&header, 4).ok_or(AcpiError::BadLength)? as usize;
    if !(HEADER..=MAX_TABLE_BYTES).contains(&length) {
        return Err(AcpiError::BadLength);
    }
    let mut data = vec![0; length];
    memory
        .read(address, &mut data)
        .ok_or(AcpiError::BadAddress)?;
    checked(&data)?;
    let signature = *data.first_chunk().ok_or(AcpiError::BadLength)?;
    Ok(Table { signature, data })
}

impl Tables {
    /// Copies every table that the root pointer at `root` leads to.
    pub fn load(memory: &impl PhysicalMemory, root: u64) -> Result<Self, AcpiError> {
        let mut pointer = [0; 36];
        memory
            .read(root, &mut pointer)
            .ok_or(AcpiError::BadAddress)?;
        if !pointer.starts_with(b"RSD PTR ") {
            return Err(AcpiError::BadSignature);
        }
        checked(&pointer[..20])?;
        if pointer[15] < 2 {
            return Err(AcpiError::TooOld);
        }
        if u32_at(&pointer, 20) != Some(pointer.len() as u32) {
            return Err(AcpiError::BadLength);
        }
        checked(&pointer)?;
        let address = pointer[24..].first_chunk().ok_or(AcpiError::BadLength)?;

        let directory = read_table(memory, u64::from_le_bytes(*address))?;
        if directory.signature != *b"XSDT" {
            return Err(AcpiError::BadSignature);
        }
        let mut tables = Self {
            list: Vec::new(),
            rejected: 0,
        };
        let (addresses, _) = directory.data[HEADER..].as_chunks::<8>();
        for address in addresses.iter().take(MAX_TABLES) {
            match read_table(memory, u64::from_le_bytes(*address)) {
                Ok(table) => tables.list.push(table),
                Err(_) => tables.rejected += 1,
            }
        }
        Ok(tables)
    }

    /// The processors and interrupt controllers, if they are described.
    pub fn interrupts(&self) -> Option<InterruptModel> {
        let table = self.list.iter().find(|t| t.signature == *b"APIC")?;
        InterruptModel::parse(&table.data)
    }
}

/// Receives device interrupts and passes them to processors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoApic {
    pub address: u32,
    /// Number of its first input, counted across all of them.
    pub first_input: u32,
}

/// A legacy interrupt line that is not connected to the input of the same
/// number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Override {
    pub line: u8,
    pub input: u32,
    pub active_low: bool,
    pub level_triggered: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct InterruptModel {
    pub processors: usize,
    pub io_apics: Vec<IoApic>,
    pub overrides: Vec<Override>,
}

impl InterruptModel {
    fn parse(table: &[u8]) -> Option<Self> {
        let mut model = Self::default();
        let mut rest = table.get(HEADER + 8..)?;
        while let [kind, length, ..] = *rest {
            // Shorter than its own header would mean never moving forward.
            if length < 2 {
                return None;
            }
            let (entry, next) = rest.split_at_checked(length as usize)?;
            match kind {
                0 => model.processors += (u32_at(entry, 4)? & 1) as usize,
                9 => model.processors += (u32_at(entry, 8)? & 1) as usize,
                1 => model.io_apics.push(IoApic {
                    address: u32_at(entry, 4)?,
                    first_input: u32_at(entry, 8)?,
                }),
                2 => {
                    let flags = u16_at(entry, 8)?;
                    model.overrides.push(Override {
                        line: *entry.get(3)?,
                        input: u32_at(entry, 4)?,
                        active_low: flags & 3 == 3,
                        level_triggered: flags >> 2 & 3 == 3,
                    });
                }
                _ => {}
            }
            rest = next;
        }
        Some(model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u64 = 0x1000;
    const DIRECTORY: usize = 0x100;
    const MADT: usize = 0x200;

    struct Firmware(Vec<u8>);

    impl PhysicalMemory for Firmware {
        fn read(&self, address: u64, buffer: &mut [u8]) -> Option<()> {
            let start = usize::try_from(address.checked_sub(ROOT)?).ok()?;
            let end = start.checked_add(buffer.len())?;
            buffer.copy_from_slice(self.0.get(start..end)?);
            Some(())
        }
    }

    fn fix(data: &mut [u8], checksum: usize) {
        data[checksum] = 0;
        let sum = data.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
        data[checksum] = 0u8.wrapping_sub(sum);
    }

    fn table(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = vec![0; HEADER];
        out[..4].copy_from_slice(signature);
        out[4..8].copy_from_slice(&((HEADER + body.len()) as u32).to_le_bytes());
        out.extend(body);
        fix(&mut out, 9);
        out
    }

    fn madt_body() -> Vec<u8> {
        let mut body = vec![0; 8];
        body.extend([0, 8, 0, 0, 1, 0, 0, 0]); // enabled processor
        body.extend([0, 8, 1, 1, 0, 0, 0, 0]); // disabled processor
        body.extend([9, 16, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        body.extend([1, 12, 0, 0, 0, 0, 0xC0, 0xFE, 24, 0, 0, 0]);
        body.extend([2, 10, 0, 9, 9, 0, 0, 0, 0x0F, 0]);
        body.extend([2, 10, 0, 0, 2, 0, 0, 0, 0, 0]);
        body.extend([99, 3, 0]); // unknown, to be skipped
        body
    }

    fn firmware() -> Firmware {
        let mut memory = vec![0; 0x400];
        let mut pointer = [0u8; 36];
        pointer[..8].copy_from_slice(b"RSD PTR ");
        pointer[15] = 2;
        pointer[20] = 36;
        pointer[24..32].copy_from_slice(&(ROOT + DIRECTORY as u64).to_le_bytes());
        fix(&mut pointer[..20], 8);
        fix(&mut pointer, 32);
        memory[..36].copy_from_slice(&pointer);
        let mut put = |at: usize, data: Vec<u8>| memory[at..at + data.len()].copy_from_slice(&data);
        let mut list = (ROOT + MADT as u64).to_le_bytes().to_vec();
        list.extend(0xDEAD_0000u64.to_le_bytes());
        put(DIRECTORY, table(b"XSDT", &list));
        put(MADT, table(b"APIC", &madt_body()));
        Firmware(memory)
    }

    #[test]
    fn finds_processors_and_interrupt_controllers() {
        let tables = Tables::load(&firmware(), ROOT).unwrap();
        assert_eq!((tables.list.len(), tables.rejected), (1, 1));
        let model = tables.interrupts().unwrap();
        assert_eq!(model.processors, 2);
        let io_apic = IoApic {
            address: 0xFEC0_0000,
            first_input: 24,
        };
        assert_eq!(model.io_apics, [io_apic]);
        let changed = Override {
            line: 9,
            input: 9,
            active_low: true,
            level_triggered: true,
        };
        let moved = Override {
            line: 0,
            input: 2,
            active_low: false,
            level_triggered: false,
        };
        assert_eq!(model.overrides, [changed, moved]);
    }

    #[test]
    fn rejects_entries_that_would_loop_or_overrun() {
        for tail in [[0, 0].as_slice(), &[0, 1], &[0, 9, 0], &[1, 4, 0, 0]] {
            let mut body = vec![0; 8];
            body.extend(tail);
            assert_eq!(InterruptModel::parse(&table(b"APIC", &body)), None);
        }
    }

    #[test]
    fn every_damaged_byte_is_noticed_and_none_panics() {
        let good = firmware().0;
        let madt = MADT..MADT + HEADER + madt_body().len();
        for index in (0..36).chain(DIRECTORY..DIRECTORY + HEADER + 16) {
            for change in [1, 0x80, 0xFF] {
                let mut data = good.clone();
                data[index] ^= change;
                assert!(Tables::load(&Firmware(data), ROOT).is_err(), "{index}");
            }
        }
        for index in madt.clone() {
            let mut data = good.clone();
            data[index] ^= 0xFF;
            let tables = Tables::load(&Firmware(data), ROOT).unwrap();
            assert!(tables.interrupts().is_none());
        }
        // With a corrected checksum, damage reaches the table parser.
        for index in madt.clone() {
            for value in 0..=255 {
                let mut table = good[madt.clone()].to_vec();
                table[index - MADT] = value;
                let _ = InterruptModel::parse(&table);
                let _ = InterruptModel::parse(&table[..index - MADT]);
            }
        }
        for length in 0..good.len() {
            let _ = Tables::load(&Firmware(good[..length].to_vec()), ROOT);
        }
    }
}
