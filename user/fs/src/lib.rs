//! Reads the volumes that `build_volume` in `tools/image.py` writes. Nothing on
//! a volume is trusted.
//!
//! Each sector holds 508 bytes of contents and a checksum. Sector 0 describes
//! the volume. Every file and directory is one run of the sectors after it.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use ynot_abi::devices::SECTOR_SIZE;
use ynot_abi::files::{FileError, Kind, MAX_FILE_NAME};

const MAGIC: &[u8; 8] = b"YNOTVOL\0";
const VERSION: u32 = 1;

/// Contents of a sector, without its checksum.
pub const PAYLOAD: usize = SECTOR_SIZE - 4;
const ENTRY_SIZE: usize = 64;

pub trait Disk {
    fn sectors(&self) -> u64;
    fn read(&mut self, sector: u64, data: &mut [u8; SECTOR_SIZE]) -> Result<(), FileError>;
}

/// Where a file or directory is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub kind: Kind,
    first: u64,
    /// In bytes, for a directory too.
    length: u64,
}

impl Node {
    /// Bytes in a file, or entries in a directory.
    pub fn length(&self) -> u64 {
        match self.kind {
            Kind::File => self.length,
            Kind::Directory => self.length / ENTRY_SIZE as u64,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    name: [u8; MAX_FILE_NAME],
    name_length: usize,
    pub node: Node,
}

impl Entry {
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_length]
    }
}

pub struct Volume<D> {
    disk: D,
    sectors: u64,
    root: Node,
    /// The sector that `buffer` holds.
    cached: Option<u64>,
    buffer: [u8; SECTOR_SIZE],
}

/// CRC-32 as in zlib.
fn crc32(parts: [&[u8]; 2]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut value = index as u32;
            let mut bit = 0;
            while bit < 8 {
                value = value >> 1 ^ if value & 1 != 0 { 0xEDB8_8320 } else { 0 };
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    let bytes = parts.into_iter().flatten();
    !bytes.fold(!0, |crc, byte| {
        crc >> 8 ^ TABLE[(crc as u8 ^ byte) as usize]
    })
}

/// Panics if the range is outside `data`; every caller passes constants.
fn number(data: &[u8], at: usize) -> u64 {
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&data[at..at + 8]);
    u64::from_le_bytes(bytes)
}

fn is_valid_name(name: &[u8]) -> bool {
    let printable = |b: &u8| (b' '..=b'~').contains(b) && *b != b'/';
    !name.is_empty() && name.iter().all(printable) && name != b"." && name != b".."
}

impl<D: Disk> Volume<D> {
    pub fn open(disk: D) -> Result<Self, FileError> {
        let nothing = Node {
            kind: Kind::Directory,
            first: 1,
            length: 0,
        };
        let mut volume = Self {
            disk,
            sectors: 1,
            root: nothing,
            cached: None,
            buffer: [0; SECTOR_SIZE],
        };
        let loaded = volume.load(0);
        let header = &volume.buffer;
        // Decided before the checksum, which other disks do not have.
        if loaded != Err(FileError::Unreadable)
            && (header[..8] != *MAGIC || number(header, 8) != VERSION as u64)
        {
            return Err(FileError::NotAVolume);
        }
        loaded?;
        let (sectors, first, length) = (number(header, 16), number(header, 24), number(header, 32));
        if sectors > volume.disk.sectors() {
            return Err(FileError::Damaged);
        }
        volume.sectors = sectors;
        volume.root = volume.node(Kind::Directory, first, length)?;
        Ok(volume)
    }

    pub fn root(&self) -> Node {
        self.root
    }

    /// Checks that a node lies inside the volume.
    fn node(&self, kind: Kind, first: u64, length: u64) -> Result<Node, FileError> {
        let end = first.checked_add(length.div_ceil(PAYLOAD as u64));
        let whole = kind == Kind::File || length.is_multiple_of(ENTRY_SIZE as u64);
        if first == 0 || end.is_none_or(|end| end > self.sectors) || !whole {
            return Err(FileError::Damaged);
        }
        Ok(Node {
            kind,
            first,
            length,
        })
    }

    fn load(&mut self, sector: u64) -> Result<(), FileError> {
        if self.cached == Some(sector) {
            return Ok(());
        }
        self.cached = None;
        self.disk.read(sector, &mut self.buffer)?;
        let (contents, checksum) = self.buffer.split_at(PAYLOAD);
        if crc32([contents, &sector.to_le_bytes()]).to_le_bytes() != checksum {
            return Err(FileError::Damaged);
        }
        self.cached = Some(sector);
        Ok(())
    }

    /// Reads contents from `offset`. Returns how much, which is less than asked
    /// for only at the end.
    fn copy(&mut self, node: Node, offset: u64, buffer: &mut [u8]) -> Result<usize, FileError> {
        let rest = node.length.saturating_sub(offset);
        let wanted = usize::try_from(rest).map_or(buffer.len(), |rest| rest.min(buffer.len()));
        let mut done = 0;
        while done < wanted {
            let at = offset + done as u64;
            self.load(node.first + at / PAYLOAD as u64)?;
            let start = (at % PAYLOAD as u64) as usize;
            let size = (PAYLOAD - start).min(wanted - done);
            buffer[done..done + size].copy_from_slice(&self.buffer[start..start + size]);
            done += size;
        }
        Ok(wanted)
    }

    pub fn read(&mut self, file: Node, offset: u64, buffer: &mut [u8]) -> Result<usize, FileError> {
        match file.kind {
            Kind::File => self.copy(file, offset, buffer),
            Kind::Directory => Err(FileError::WrongKind),
        }
    }

    pub fn entry(&mut self, directory: Node, index: u64) -> Result<Entry, FileError> {
        if directory.kind != Kind::Directory {
            return Err(FileError::WrongKind);
        }
        if index >= directory.length() {
            return Err(FileError::NotFound);
        }
        let mut data = [0; ENTRY_SIZE];
        self.copy(directory, index * ENTRY_SIZE as u64, &mut data)?;
        let mut name = [0; MAX_FILE_NAME];
        name.copy_from_slice(&data[..MAX_FILE_NAME]);
        let name_length = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        if !is_valid_name(&name[..name_length]) {
            return Err(FileError::Damaged);
        }
        let kind = Kind::from_code(data[MAX_FILE_NAME]).ok_or(FileError::Damaged)?;
        Ok(Entry {
            name,
            name_length,
            node: self.node(kind, number(&data, 48), number(&data, 56))?,
        })
    }

    /// Follows a path of names separated by `/`. The empty path is `from`.
    pub fn find(&mut self, from: Node, path: &[u8]) -> Result<Node, FileError> {
        let mut node = from;
        if !path.is_empty() {
            for name in path.split(|b| *b == b'/') {
                node = self.child(node, name)?;
            }
        }
        Ok(node)
    }

    fn child(&mut self, directory: Node, name: &[u8]) -> Result<Node, FileError> {
        if directory.kind != Kind::Directory {
            return Err(FileError::WrongKind);
        }
        // Entries are sorted. If they are not, names are missed, and no more.
        let (mut low, mut high) = (0, directory.length());
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = self.entry(directory, middle)?;
            match entry.name().cmp(name) {
                core::cmp::Ordering::Equal => return Ok(entry.node),
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
            }
        }
        Err(FileError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shared, so that a test can look at a volume in many states.
    #[derive(Clone)]
    struct Memory(Vec<u8>);

    impl Disk for Memory {
        fn sectors(&self) -> u64 {
            (self.0.len() / SECTOR_SIZE) as u64
        }

        fn read(&mut self, sector: u64, data: &mut [u8; SECTOR_SIZE]) -> Result<(), FileError> {
            let start = sector as usize * SECTOR_SIZE;
            let found = self.0.get(start..start + SECTOR_SIZE);
            data.copy_from_slice(found.ok_or(FileError::Unreadable)?);
            Ok(())
        }
    }

    fn seal(sector: u64, contents: &[u8]) -> Vec<u8> {
        let mut data = contents.to_vec();
        data.resize(PAYLOAD, 0);
        let checksum = crc32([&data, &sector.to_le_bytes()]);
        data.extend(checksum.to_le_bytes());
        data
    }

    /// Returns the first sector and the length.
    fn store(disk: &mut Vec<u8>, contents: &[u8]) -> (u64, u64) {
        let first = (disk.len() / SECTOR_SIZE) as u64;
        for (sector, part) in (first..).zip(contents.chunks(PAYLOAD)) {
            disk.extend(seal(sector, part));
        }
        (first, contents.len() as u64)
    }

    fn entry(name: &str, kind: Kind, (first, length): (u64, u64)) -> Vec<u8> {
        let mut data = name.as_bytes().to_vec();
        data.resize(MAX_FILE_NAME, 0);
        data.extend([kind as u8, 0, 0, 0, 0, 0, 0, 0]);
        data.extend(first.to_le_bytes());
        data.extend(length.to_le_bytes());
        data
    }

    fn superblock(sectors: u64, (first, length): (u64, u64)) -> Vec<u8> {
        let mut data = MAGIC.to_vec();
        for value in [VERSION as u64, sectors, first, length] {
            data.extend(value.to_le_bytes());
        }
        seal(0, &data)
    }

    fn finish(mut disk: Vec<u8>, root: &[u8]) -> Memory {
        let root = store(&mut disk, root);
        let header = superblock((disk.len() / SECTOR_SIZE) as u64, root);
        disk[..SECTOR_SIZE].copy_from_slice(&header);
        Memory(disk)
    }

    fn contents(length: usize) -> Vec<u8> {
        (0..length).map(|i| (i * 7 + i / 256) as u8).collect()
    }

    const BIG: usize = 3 * PAYLOAD + 11;

    fn sample() -> Memory {
        let mut disk = vec![0; SECTOR_SIZE];
        let big = store(&mut disk, &contents(BIG));
        let inner = [
            entry("big", Kind::File, big),
            entry("empty", Kind::File, (1, 0)),
        ];
        let inner = store(&mut disk, &inner.concat());
        // More than fits in a sector.
        let mut root = Vec::new();
        for index in 10..40 {
            root.extend(entry(&format!("{index}"), Kind::File, (1, index)));
        }
        root.extend(entry("inner", Kind::Directory, inner));
        finish(disk, &root)
    }

    #[test]
    fn the_checksum_is_the_one_in_zlib() {
        assert_eq!(crc32([b"1234", b"56789"]), 0xCBF4_3926);
    }

    #[test]
    fn finds_files_by_path() {
        let mut v = Volume::open(sample()).unwrap();
        let root = v.root();
        assert_eq!((root.kind, root.length()), (Kind::Directory, 31));
        for index in 10..40 {
            let name = index.to_string();
            assert_eq!(v.find(root, name.as_bytes()).unwrap().length(), index);
        }
        assert_eq!(v.find(root, b""), Ok(root));
        let inner = v.find(root, b"inner").unwrap();
        assert_eq!(v.find(inner, b"big"), v.find(root, b"inner/big"));
        assert_eq!(v.entry(root, 30).unwrap().name(), b"inner");
        assert_eq!(v.entry(root, 31).unwrap_err(), FileError::NotFound);
    }

    #[test]
    fn nothing_leads_up_or_around() {
        let mut v = Volume::open(sample()).unwrap();
        let root = v.root();
        let inner = v.find(root, b"inner").unwrap();
        for path in ["..", ".", "../10", "/", "/big", "big/", "", "nothing"] {
            let found = v.find(inner, path.as_bytes());
            match path {
                "" => assert_eq!(found, Ok(inner)),
                "big/" => assert_eq!(found, Err(FileError::WrongKind)),
                _ => assert_eq!(found, Err(FileError::NotFound), "{path}"),
            }
        }
        assert_eq!(v.find(root, b"10/x"), Err(FileError::WrongKind));
    }

    #[test]
    fn reads_any_part_of_a_file() {
        let mut v = Volume::open(sample()).unwrap();
        let root = v.root();
        let big = v.find(root, b"inner/big").unwrap();
        let expected = contents(BIG);
        for offset in (0..BIG).step_by(97).chain([BIG - 1, BIG, BIG + 1]) {
            for size in [0, 1, PAYLOAD, PAYLOAD + 1, BIG] {
                let mut buffer = vec![0; size];
                let read = v.read(big, offset as u64, &mut buffer).unwrap();
                let rest = &expected[offset.min(BIG)..];
                assert_eq!(buffer[..read], rest[..size.min(rest.len())]);
            }
        }
        assert_eq!(v.read(big, u64::MAX, &mut [0; 9]), Ok(0));
        let empty = v.find(root, b"inner/empty").unwrap();
        assert_eq!(v.read(empty, 0, &mut [0; 9]), Ok(0));
        assert_eq!(v.read(root, 0, &mut [0; 9]), Err(FileError::WrongKind));
        assert_eq!(v.entry(big, 0).unwrap_err(), FileError::WrongKind);
    }

    /// Reads everything, to any depth that a path can reach.
    fn read_all(disk: Memory) -> Result<Vec<u8>, FileError> {
        fn walk(v: &mut Volume<Memory>, node: Node, depth: u32) -> Result<Vec<u8>, FileError> {
            let mut all = Vec::new();
            if node.kind == Kind::File {
                all.resize(node.length() as usize, 0);
                v.read(node, 0, &mut all)?;
            } else if depth > 0 {
                for index in 0..node.length() {
                    let entry = v.entry(node, index)?;
                    all.extend(entry.name());
                    all.extend(walk(v, entry.node, depth - 1)?);
                }
            }
            Ok(all)
        }
        let mut volume = Volume::open(disk)?;
        let root = volume.root();
        walk(&mut volume, root, 5)
    }

    #[test]
    fn every_changed_byte_is_noticed() {
        let good = sample();
        assert!(read_all(good.clone()).is_ok());
        for position in 0..good.0.len() {
            let mut bad = good.clone();
            bad.0[position] ^= 0x10;
            let error = read_all(bad).unwrap_err();
            assert!(matches!(error, FileError::Damaged | FileError::NotAVolume));
        }
    }

    #[test]
    fn misplaced_and_missing_sectors_are_noticed() {
        let good = sample();
        let mut swapped = good.clone();
        let (one, two) = swapped.0[SECTOR_SIZE..3 * SECTOR_SIZE].split_at_mut(SECTOR_SIZE);
        one.swap_with_slice(two);
        assert_eq!(read_all(swapped), Err(FileError::Damaged));
        for sectors in 0..good.sectors() as usize {
            let short = Memory(good.0[..sectors * SECTOR_SIZE].to_vec());
            assert!(read_all(short).is_err());
        }
        assert_eq!(read_all(Memory(vec![0; 4096])), Err(FileError::NotAVolume));
    }

    /// Valid checksums, but contents that no honest tool would write.
    #[test]
    fn hostile_volumes_are_refused() {
        let start = || vec![0; SECTOR_SIZE];
        for location in [(0, 1), (1, u64::MAX), (u64::MAX, 1), (3, 1), (1, 2 * 508)] {
            let disk = finish(start(), &entry("x", Kind::File, location));
            assert_eq!(read_all(disk), Err(FileError::Damaged), "{location:?}");
        }
        for name in ["", ".", "..", "a/b", "a\nb", "\u{e9}"] {
            let disk = finish(start(), &entry(name, Kind::File, (1, 0)));
            assert_eq!(read_all(disk), Err(FileError::Damaged), "{name:?}");
        }
        let mut unknown = entry("x", Kind::File, (1, 0));
        unknown[MAX_FILE_NAME] = 9;
        assert_eq!(read_all(finish(start(), &unknown)), Err(FileError::Damaged));
        // Part of an entry.
        let partial = finish(start(), &entry("x", Kind::File, (1, 0))[..63]);
        assert_eq!(read_all(partial), Err(FileError::Damaged));
        // Claims to be larger than the disk.
        let mut large = finish(start(), &entry("x", Kind::File, (1, 0)));
        large.0[..SECTOR_SIZE].copy_from_slice(&superblock(99, (1, 64)));
        assert_eq!(read_all(large), Err(FileError::Damaged));
        // A directory that contains itself is harmless: paths are finite.
        let circle = finish(start(), &entry("x", Kind::Directory, (1, 64)));
        let mut volume = Volume::open(circle).unwrap();
        let root = volume.root();
        assert_eq!(volume.find(root, b"x/x/x"), Ok(root));
    }
}
