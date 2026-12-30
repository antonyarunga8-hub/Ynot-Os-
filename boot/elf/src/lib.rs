//! A deliberately strict ELF64 reader for the kernel and for programs.
//!
//! It accepts only what the Ynot OS kernel build produces: a little-endian,
//! statically linked x86-64 executable whose loadable segments are page aligned,
//! sorted, non-overlapping and never both writable and executable. Input is
//! treated as hostile; no input may cause a panic.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::ops::Range;

pub const MAX_SEGMENTS: usize = 8;
const PAGE: u64 = 4096;
const HEADER_LEN: usize = 64;
const PROGRAM_HEADER_LEN: usize = 56;
const PT_LOAD: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElfError {
    Truncated,
    NotElf64LittleEndian,
    NotX86_64Executable,
    BadProgramHeaders,
    TooManySegments,
    NoSegments,
    BadSegmentBounds,
    MisalignedSegment,
    OutOfOrderSegments,
    WritableAndExecutable,
    OutsideAllowedRange,
    BadEntryPoint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    pub vaddr: u64,
    pub mem_size: u64,
    pub file_offset: usize,
    pub file_size: usize,
    pub writable: bool,
    pub executable: bool,
}

impl Segment {
    /// Address of the last byte of the final page. Cannot overflow for a segment
    /// returned by [`Image::parse`].
    pub fn page_end(&self) -> u64 {
        (self.vaddr + self.mem_size - 1) / PAGE * PAGE + (PAGE - 1)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Image {
    pub entry: u64,
    segments: [Segment; MAX_SEGMENTS],
    count: usize,
}

fn bytes<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N], ElfError> {
    let end = offset.checked_add(N).ok_or(ElfError::Truncated)?;
    data.get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or(ElfError::Truncated)
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, ElfError> {
    bytes(data, offset).map(u16::from_le_bytes)
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, ElfError> {
    bytes(data, offset).map(u32::from_le_bytes)
}

fn u64_at(data: &[u8], offset: usize) -> Result<u64, ElfError> {
    bytes(data, offset).map(u64::from_le_bytes)
}

impl Image {
    /// Parses `data`, requiring every segment to lie inside `allowed`.
    pub fn parse(data: &[u8], allowed: Range<u64>) -> Result<Self, ElfError> {
        if data.len() < HEADER_LEN {
            return Err(ElfError::Truncated);
        }
        // Magic, 64-bit class, little-endian, current version.
        if data[..7] != [0x7F, b'E', b'L', b'F', 2, 1, 1] {
            return Err(ElfError::NotElf64LittleEndian);
        }
        // ET_EXEC and EM_X86_64.
        if u16_at(data, 16)? != 2 || u16_at(data, 18)? != 62 {
            return Err(ElfError::NotX86_64Executable);
        }
        let entry = u64_at(data, 24)?;
        let table = usize::try_from(u64_at(data, 32)?).map_err(|_| ElfError::BadProgramHeaders)?;
        if u16_at(data, 54)? as usize != PROGRAM_HEADER_LEN {
            return Err(ElfError::BadProgramHeaders);
        }

        let mut image = Self {
            entry,
            segments: [Segment::default(); MAX_SEGMENTS],
            count: 0,
        };
        for index in 0..u16_at(data, 56)? as usize {
            let header = table
                .checked_add(index * PROGRAM_HEADER_LEN)
                .ok_or(ElfError::BadProgramHeaders)?;
            if u32_at(data, header)? == PT_LOAD
                && let Some(segment) = Self::segment(data, header, &allowed)?
            {
                image.push(segment)?;
            }
        }

        if image.count == 0 {
            return Err(ElfError::NoSegments);
        }
        let entry_ok = image
            .segments()
            .iter()
            .any(|s| s.executable && entry >= s.vaddr && entry - s.vaddr < s.file_size as u64);
        if entry_ok {
            Ok(image)
        } else {
            Err(ElfError::BadEntryPoint)
        }
    }

    fn segment(
        data: &[u8],
        header: usize,
        allowed: &Range<u64>,
    ) -> Result<Option<Segment>, ElfError> {
        let flags = u32_at(data, header.checked_add(4).ok_or(ElfError::Truncated)?)?;
        let file_offset = u64_at(data, header + 8)?;
        let vaddr = u64_at(data, header + 16)?;
        let file_size = u64_at(data, header + 32)?;
        let mem_size = u64_at(data, header + 40)?;

        if mem_size == 0 {
            return Ok(None);
        }
        let file_end = file_offset.checked_add(file_size);
        if file_size > mem_size || file_end.is_none_or(|end| end > data.len() as u64) {
            return Err(ElfError::BadSegmentBounds);
        }
        if !vaddr.is_multiple_of(PAGE) {
            return Err(ElfError::MisalignedSegment);
        }
        // The last page of the address space is excluded so that page rounding
        // can never overflow.
        let limit = allowed.end.min(u64::MAX - 2 * PAGE);
        let end = vaddr.checked_add(mem_size);
        if vaddr < allowed.start || end.is_none_or(|end| end > limit) {
            return Err(ElfError::OutsideAllowedRange);
        }
        let (executable, writable) = (flags & 1 != 0, flags & 2 != 0);
        if executable && writable {
            return Err(ElfError::WritableAndExecutable);
        }
        Ok(Some(Segment {
            vaddr,
            mem_size,
            file_offset: file_offset as usize,
            file_size: file_size as usize,
            writable,
            executable,
        }))
    }

    fn push(&mut self, segment: Segment) -> Result<(), ElfError> {
        if let Some(last) = self.segments().last()
            && segment.vaddr <= last.page_end()
        {
            return Err(ElfError::OutOfOrderSegments);
        }
        *self
            .segments
            .get_mut(self.count)
            .ok_or(ElfError::TooManySegments)? = segment;
        self.count += 1;
        Ok(())
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments[..self.count]
    }

    /// Lowest virtual address and total page-rounded length of the image.
    pub fn span(&self) -> (u64, u64) {
        let segments = self.segments();
        let start = segments[0].vaddr;
        (start, segments[self.count - 1].page_end() + 1 - start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0xFFFF_FFFF_8000_0000;
    const R: u32 = 4;
    const W: u32 = 2;
    const X: u32 = 1;

    struct Load(u64, u64, u64, u64, u32); // offset, vaddr, file size, mem size, flags

    fn build(entry: u64, loads: &[Load], len: usize) -> Vec<u8> {
        let mut out = vec![0u8; HEADER_LEN];
        out[..7].copy_from_slice(&[0x7F, b'E', b'L', b'F', 2, 1, 1]);
        out[16..18].copy_from_slice(&2u16.to_le_bytes());
        out[18..20].copy_from_slice(&62u16.to_le_bytes());
        out[24..32].copy_from_slice(&entry.to_le_bytes());
        out[32..40].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
        out[54..56].copy_from_slice(&(PROGRAM_HEADER_LEN as u16).to_le_bytes());
        out[56..58].copy_from_slice(&(loads.len() as u16).to_le_bytes());
        for l in loads {
            out.extend(PT_LOAD.to_le_bytes());
            out.extend(l.4.to_le_bytes());
            for v in [l.0, l.1, l.1, l.2, l.3, PAGE] {
                out.extend(v.to_le_bytes());
            }
        }
        out.resize(len, 0xCC);
        out
    }

    fn good() -> Vec<u8> {
        build(
            BASE + 0x10,
            &[
                Load(0x1000, BASE, 0x800, 0x800, R | X),
                Load(0x2000, BASE + 0x1000, 0x100, 0x3000, R | W),
            ],
            0x3000,
        )
    }

    fn one(load: Load) -> Result<Image, ElfError> {
        Image::parse(&build(BASE, &[load], 0x3000), BASE..u64::MAX)
    }

    #[test]
    fn accepts_a_well_formed_image() {
        let image = Image::parse(&good(), BASE..u64::MAX).unwrap();
        assert_eq!(image.segments().len(), 2);
        assert_eq!(image.span(), (BASE, 0x4000));
        assert!(image.segments()[0].executable && !image.segments()[0].writable);
    }

    #[test]
    fn rejects_unsafe_or_malformed_segments() {
        use ElfError::*;
        let cases = [
            (
                Load(0x1000, BASE, 0x800, 0x800, R | W | X),
                WritableAndExecutable,
            ),
            (
                Load(0x1000, BASE + 8, 0x800, 0x800, R | X),
                MisalignedSegment,
            ),
            (Load(0x1000, BASE, 0x9000, 0x9000, R | X), BadSegmentBounds),
            (Load(0x1000, BASE, 0x800, 0x700, R | X), BadSegmentBounds),
            (Load(u64::MAX, BASE, 0x800, 0x800, R | X), BadSegmentBounds),
            (
                Load(0x1000, 0x10_0000, 0x800, 0x800, R | X),
                OutsideAllowedRange,
            ),
            (
                Load(0x1000, BASE, 0x800, u64::MAX, R | X),
                OutsideAllowedRange,
            ),
            (Load(0x1000, BASE, 0x800, 0x800, R), BadEntryPoint),
            (Load(0x1000, BASE, 0, 0, R | X), NoSegments),
        ];
        for (load, expected) in cases {
            assert_eq!(one(load).unwrap_err(), expected);
        }
    }

    #[test]
    fn rejects_segments_that_share_a_page() {
        let data = build(
            BASE,
            &[
                Load(0x1000, BASE, 0x800, 0x1001, R | X),
                Load(0x2000, BASE + 0x1000, 0x10, 0x10, R | W),
            ],
            0x3000,
        );
        assert_eq!(
            Image::parse(&data, BASE..u64::MAX).unwrap_err(),
            ElfError::OutOfOrderSegments
        );
    }

    #[test]
    fn every_truncation_is_an_error() {
        let data = good();
        for len in 0..0x2100 {
            assert!(
                Image::parse(&data[..len], BASE..u64::MAX).is_err(),
                "length {len}"
            );
        }
    }

    #[test]
    fn arbitrary_header_corruption_never_panics() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let pristine = good();
        let mut data = pristine.clone();
        for _ in 0..200_000 {
            data[..0x200].copy_from_slice(&pristine[..0x200]);
            for _ in 0..1 + next() % 8 {
                let at = (next() % (HEADER_LEN + 2 * PROGRAM_HEADER_LEN) as u64) as usize;
                data[at] = next() as u8;
            }
            if let Ok(image) = Image::parse(&data, BASE..u64::MAX) {
                let (start, len) = image.span();
                assert!(start >= BASE && len.is_multiple_of(PAGE) && len > 0);
            }
        }
    }
}
