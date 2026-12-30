//! The program archive that the boot loader hands over.
//!
//! Layout, little-endian: the magic, a version, an entry count, then for each
//! entry a zero-padded name, an offset and a length. `tools/image.py` writes it.
//! Input is treated as hostile; no input may cause a panic.

use crate::name::Name;
use ynot_abi::MAX_NAME;

const MAGIC: &[u8; 8] = b"YNOTPROG";
const VERSION: u32 = 1;
const HEADER: usize = 16;
const NAME: usize = MAX_NAME;
const ENTRY: usize = NAME + 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    Truncated,
    BadMagic,
    BadVersion,
    BadName,
    DuplicateName,
    BadBounds,
}

/// A checked archive.
#[derive(Clone, Copy, Debug)]
pub struct Archive<'a> {
    data: &'a [u8],
    count: usize,
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, ArchiveError> {
    data.get(offset..)
        .and_then(|rest| rest.first_chunk())
        .map(|bytes| u32::from_le_bytes(*bytes))
        .ok_or(ArchiveError::Truncated)
}

impl<'a> Archive<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, ArchiveError> {
        if !data.starts_with(MAGIC) {
            return Err(ArchiveError::BadMagic);
        }
        if u32_at(data, 8)? != VERSION {
            return Err(ArchiveError::BadVersion);
        }
        let count = u32_at(data, 12)? as usize;
        // Checked before looping, so that a huge count cannot waste time.
        if count > (data.len() - HEADER) / ENTRY {
            return Err(ArchiveError::Truncated);
        }
        let this = Self { data, count };
        for index in 0..count {
            let (name, _) = this.entry(index)?;
            for earlier in 0..index {
                if this.entry(earlier)?.0 == name {
                    return Err(ArchiveError::DuplicateName);
                }
            }
        }
        Ok(this)
    }

    fn entry(&self, index: usize) -> Result<(Name, &'a [u8]), ArchiveError> {
        let start = HEADER + index * ENTRY;
        let field = self
            .data
            .get(start..start + NAME)
            .ok_or(ArchiveError::Truncated)?;
        let length = field.iter().position(|b| *b == 0).unwrap_or(NAME);
        let (name, padding) = field.split_at(length);
        if padding.iter().any(|b| *b != 0) {
            return Err(ArchiveError::BadName);
        }
        let name = Name::new(name).ok_or(ArchiveError::BadName)?;
        let offset = u32_at(self.data, start + NAME)? as usize;
        let length = u32_at(self.data, start + NAME + 4)? as usize;
        let file = offset
            .checked_add(length)
            .and_then(|end| self.data.get(offset..end))
            .ok_or(ArchiveError::BadBounds)?;
        Ok((name, file))
    }

    pub fn entries(&self) -> impl Iterator<Item = (Name, &'a [u8])> + '_ {
        (0..self.count).filter_map(|index| self.entry(index).ok())
    }

    pub fn find(&self, name: Name) -> Option<&'a [u8]> {
        let mut entries = self.entries();
        entries
            .find(|(entry, _)| *entry == name)
            .map(|(_, file)| file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(entries: &[(&str, u32, u32)], data: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(VERSION.to_le_bytes());
        out.extend((entries.len() as u32).to_le_bytes());
        for (name, offset, length) in entries {
            let mut field = [0; NAME];
            field[..name.len()].copy_from_slice(name.as_bytes());
            out.extend(field);
            out.extend(offset.to_le_bytes());
            out.extend(length.to_le_bytes());
        }
        out.extend(data);
        out
    }

    #[test]
    fn finds_programs_by_name() {
        let data = build(&[("init", 64, 3), ("echo-2", 67, 2)], b"abcde");
        let archive = Archive::parse(&data).unwrap();
        let find = |name: &str| archive.find(Name::new(name.as_bytes()).unwrap());
        assert_eq!(find("init"), Some(&b"abc"[..]));
        assert_eq!(find("echo-2"), Some(&b"de"[..]));
        assert_eq!(find("echo"), None);
        assert_eq!(archive.entries().count(), 2);
    }

    #[test]
    fn rejects_malformed_archives() {
        use ArchiveError::*;
        let check = |entries: &[_], error| {
            assert_eq!(Archive::parse(&build(entries, b"abc")).unwrap_err(), error);
        };
        check(&[("a", 40, 4)], BadBounds);
        check(&[("a", u32::MAX, u32::MAX)], BadBounds);
        check(&[("", 40, 1)], BadName);
        check(&[("A", 40, 1)], BadName);
        check(&[("a\0b", 40, 1)], BadName);
        check(&[("a", 64, 1), ("a", 64, 1)], DuplicateName);
        assert_eq!(Archive::parse(b"").unwrap_err(), BadMagic);
        assert_eq!(Archive::parse(MAGIC).unwrap_err(), Truncated);
        let mut huge = build(&[], b"");
        huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Archive::parse(&huge).unwrap_err(), Truncated);
    }

    #[test]
    fn no_truncation_or_single_byte_change_panics() {
        let good = build(&[("init", 64, 3), ("echo", 67, 2)], b"abcde");
        for length in 0..good.len() {
            let _ = Archive::parse(&good[..length]);
        }
        for index in 0..good.len() {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut data = good.clone();
                data[index] = value;
                if let Ok(archive) = Archive::parse(&data) {
                    assert_eq!(archive.entries().count(), archive.count);
                }
            }
        }
    }
}
