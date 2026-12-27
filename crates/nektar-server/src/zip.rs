//! A zip file, written whole in memory and read back: each entry stored as it is, not
//! compressed, with a UTF-8 name. Enough for an export, which any unzip tool and file manager
//! opens, and to import one, without a crate for it. Entries are small (a skill's files are at
//! most 32 MB together), so there is no zip64.
//!
//! A zip other tools made is read too, entry by entry ([`list`]): stored or deflated, and never
//! more of an entry than the caller allows, whatever the zip says of its size.

use std::io::Read;

/// The CRC-32 a zip keeps of each entry (the IEEE polynomial, reflected), by its table.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut n: u32 = 0;
    while n < 256 {
        let mut c = n;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[n as usize] = c;
        n += 1;
    }
    table
};

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc = CRC_TABLE[((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// "version 2.0", needed to read plain stored entries.
const VERSION: u16 = 20;
/// Made on Unix, at version 2.0. Unzip tools read a name from an MS-DOS zip in its old code
/// page, whatever the UTF-8 flag says; from Unix, as UTF-8.
const MADE_BY: u16 = 3 << 8 | VERSION;
/// A plain file, which its owner can write and anyone read (`-rw-r--r--`).
const FILE_MODE: u32 = 0o100_644 << 16;
/// The name is UTF-8.
const UTF8: u16 = 1 << 11;

/// Why a zip couldn't be written: an entry or the whole past what a zip without zip64 holds.
#[derive(Debug)]
pub struct TooLarge;

impl std::fmt::Display for TooLarge {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("too large for a zip file")
    }
}

impl std::error::Error for TooLarge {}

fn u32_of(n: usize) -> Result<u32, TooLarge> {
    u32::try_from(n).map_err(|_| TooLarge)
}

fn u16_of(n: usize) -> Result<u16, TooLarge> {
    u16::try_from(n).map_err(|_| TooLarge)
}

pub struct ZipWriter {
    bytes: Vec<u8>,
    /// the central directory, written at the end
    directory: Vec<u8>,
    entries: usize,
    /// the MS-DOS time and date every entry has
    time: u16,
    date: u16,
}

impl ZipWriter {
    /// A zip whose entries are dated `modified`, in milliseconds since 1970 (UTC).
    pub fn new(modified: i64) -> Self {
        let (time, date) = dos_time(modified);
        ZipWriter {
            bytes: Vec::new(),
            directory: Vec::new(),
            entries: 0,
            time,
            date,
        }
    }

    /// Adds a file at `path`, which uses `/` between folders.
    pub fn add(&mut self, path: &str, contents: &[u8]) -> Result<(), TooLarge> {
        let name = path.as_bytes();
        let name_len = u16_of(name.len())?;
        let size = u32_of(contents.len())?;
        let offset = u32_of(self.bytes.len())?;
        let crc = crc32(contents);

        let local = &mut self.bytes;
        put32(local, 0x0403_4b50);
        put16(local, VERSION);
        put16(local, UTF8);
        put16(local, 0); // stored
        put16(local, self.time);
        put16(local, self.date);
        put32(local, crc);
        put32(local, size); // compressed
        put32(local, size);
        put16(local, name_len);
        put16(local, 0); // no extra field
        local.extend_from_slice(name);
        local.extend_from_slice(contents);

        let entry = &mut self.directory;
        put32(entry, 0x0201_4b50);
        put16(entry, MADE_BY);
        put16(entry, VERSION); // needed
        put16(entry, UTF8);
        put16(entry, 0);
        put16(entry, self.time);
        put16(entry, self.date);
        put32(entry, crc);
        put32(entry, size);
        put32(entry, size);
        put16(entry, name_len);
        put16(entry, 0); // extra field
        put16(entry, 0); // comment
        put16(entry, 0); // disk
        put16(entry, 0); // internal attributes
        put32(entry, FILE_MODE);
        put32(entry, offset);
        entry.extend_from_slice(name);

        self.entries += 1;
        u32_of(self.bytes.len() + self.directory.len() + 22)?;
        Ok(())
    }

    /// The zip file: the entries, then the directory of them.
    pub fn finish(mut self) -> Result<Vec<u8>, TooLarge> {
        let entries = u16_of(self.entries)?;
        let directory_size = u32_of(self.directory.len())?;
        let directory_offset = u32_of(self.bytes.len())?;
        self.bytes.append(&mut self.directory);
        let end = &mut self.bytes;
        put32(end, 0x0605_4b50);
        put16(end, 0); // this disk
        put16(end, 0); // the directory's disk
        put16(end, entries); // on this disk
        put16(end, entries);
        put32(end, directory_size);
        put32(end, directory_offset);
        put16(end, 0); // no comment
        Ok(self.bytes)
    }
}

/// A file in a zip: its path, with `/` between folders, and its bytes.
pub struct ZipEntry<'a> {
    pub path: String,
    pub bytes: &'a [u8],
}

/// Why a zip couldn't be read.
#[derive(Debug, PartialEq)]
pub enum ReadError {
    /// no zip's directory at its end
    NotZip,
    /// a compressed, encrypted or zip64 entry: what this reader doesn't do
    Unsupported,
    /// a part outside the file, or bytes that don't match their CRC
    Damaged,
    /// more entries, or a larger one, than the caller takes
    TooLarge,
}

/// A file a zip lists, not read yet.
pub struct Listed<'a> {
    pub path: String,
    /// a symbolic link, whose bytes are where it leads
    pub link: bool,
    /// its bytes in the zip, deflated or not
    packed: &'a [u8],
    deflated: bool,
    size: u64,
    crc: u32,
}

impl<'a> Listed<'a> {
    /// Its bytes: refused past `most`, which is checked as they are inflated.
    pub fn read(&self, most: u64) -> Result<Vec<u8>, ReadError> {
        if self.size > most {
            return Err(ReadError::TooLarge);
        }
        let mut bytes = Vec::new();
        if self.deflated {
            // one past what it says, to see that there is no more
            flate2::read::DeflateDecoder::new(self.packed)
                .take(self.size + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| ReadError::Damaged)?;
        } else {
            bytes.extend_from_slice(self.packed);
        }
        if bytes.len() as u64 != self.size || crc32(&bytes) != self.crc {
            return Err(ReadError::Damaged);
        }
        Ok(bytes)
    }

    /// Its bytes as they are in the zip, of one that isn't compressed.
    fn stored(self) -> Result<ZipEntry<'a>, ReadError> {
        if self.deflated {
            return Err(ReadError::Unsupported);
        }
        if crc32(self.packed) != self.crc {
            return Err(ReadError::Damaged);
        }
        Ok(ZipEntry {
            path: self.path,
            bytes: self.packed,
        })
    }
}

/// The files of a zip as Nektar writes them, stored, in the order its directory lists them.
pub fn read_zip(zip: &[u8]) -> Result<Vec<ZipEntry<'_>>, ReadError> {
    let listed = list(zip, usize::from(u16::MAX))?;
    listed.into_iter().map(Listed::stored).collect()
}

/// The files a zip lists, `most` at the most, in its directory's order; folders are left out.
/// Every offset and size is checked against the bytes there are, as the zip comes from outside.
pub fn list(zip: &[u8], most: usize) -> Result<Vec<Listed<'_>>, ReadError> {
    let end = directory_end(zip).ok_or(ReadError::NotZip)?;
    let count = read16(zip, end + 10).ok_or(ReadError::Damaged)?;
    let offset = read32(zip, end + 16).ok_or(ReadError::Damaged)?;
    if count == 0xFFFF || offset == 0xFFFF_FFFF {
        return Err(ReadError::Unsupported);
    }
    if usize::from(count) > most {
        return Err(ReadError::TooLarge);
    }
    let mut at = usize::try_from(offset).map_err(|_| ReadError::Damaged)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let (entry, next) = read_entry(zip, at)?;
        entries.extend(entry);
        at = next;
    }
    Ok(entries)
}

/// Where the directory's end record starts: the last one whose comment reaches the file's end.
fn directory_end(zip: &[u8]) -> Option<usize> {
    let last = zip.len().checked_sub(22)?;
    let first = last.saturating_sub(0xFFFF);
    (first..=last).rev().find(|&at| {
        read32(zip, at) == Some(0x0605_4b50)
            && read16(zip, at + 20).map(usize::from) == Some(zip.len() - at - 22)
    })
}

/// The entry the directory lists at `at`, unless it is a folder, and where the next is listed.
fn read_entry(zip: &[u8], at: usize) -> Result<(Option<Listed<'_>>, usize), ReadError> {
    use ReadError::{Damaged, Unsupported};
    let field16 = |offset| read16(zip, at + offset).map(usize::from).ok_or(Damaged);
    let field32 = |offset| read32(zip, at + offset).ok_or(Damaged);
    if field32(0)? != 0x0201_4b50 {
        return Err(Damaged);
    }
    let (flags, method) = (field16(8)?, field16(10)?);
    let crc = field32(16)?;
    let (stored, size) = (field32(20)?, field32(24)?);
    let name_len = field16(28)?;
    let next = at + 46 + name_len + field16(30)? + field16(32)?;
    let name = part(zip, at + 46, name_len).ok_or(Damaged)?;
    let path = String::from_utf8_lossy(name).into_owned();
    if path.ends_with('/') {
        return Ok((None, next));
    }
    let deflated = method == 8;
    if flags & 1 == 1 || !(method == 0 || deflated) || size == 0xFFFF_FFFF {
        return Err(Unsupported);
    }
    if !deflated && stored != size {
        return Err(Damaged);
    }
    let local = usize::try_from(field32(42)?).map_err(|_| Damaged)?;
    if read32(zip, local) != Some(0x0403_4b50) {
        return Err(Damaged);
    }
    let local_name = read16(zip, local + 26).ok_or(Damaged)?;
    let local_extra = read16(zip, local + 28).ok_or(Damaged)?;
    let data = local + 30 + usize::from(local_name) + usize::from(local_extra);
    let stored = usize::try_from(stored).map_err(|_| Damaged)?;
    let listed = Listed {
        path,
        // the file's kind on Unix, which other systems leave out
        link: field32(38)? >> 16 & 0o170_000 == 0o120_000,
        packed: part(zip, data, stored).ok_or(Damaged)?,
        deflated,
        size: u64::from(size),
        crc,
    };
    Ok((Some(listed), next))
}

fn part(zip: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    zip.get(at..at.checked_add(len)?)
}

fn read16(zip: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(part(zip, at, 2)?.try_into().ok()?))
}

fn read32(zip: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(part(zip, at, 4)?.try_into().ok()?))
}

fn put16(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}

/// A time in milliseconds since 1970 (UTC) as MS-DOS has them: the time, to two seconds, and
/// the date. MS-DOS counts from 1980 to 2107; a time outside is the nearest end.
fn dos_time(millis: i64) -> (u16, u16) {
    let seconds = millis.div_euclid(1000);
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    if year < 1980 {
        return (0, 1 << 5 | 1);
    }
    if year > 2107 {
        return (23 << 11 | 59 << 5 | 29, 127 << 9 | 12 << 5 | 31);
    }
    let of_day = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (of_day / 3600, of_day % 3600 / 60, of_day % 60);
    // each part is in range by now: the year less 1980 below 128, the hour below 24
    let pack = |parts: [(i64, u32); 3]| {
        parts.iter().fold(0u16, |packed, &(value, shift)| {
            packed | u16::try_from(value).unwrap_or(0) << shift
        })
    };
    (
        pack([(hour, 11), (minute, 5), (second / 2, 0)]),
        pack([(year - 1980, 9), (month, 5), (day, 0)]),
    )
}

/// The year, month and day of a day counted from 1970-01-01, in the proleptic Gregorian
/// calendar (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil_date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crc_is_the_one_zip_tools_check() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }

    #[test]
    fn a_time_is_dated_as_ms_dos_dates_it() {
        // 2026-12-12 13:45:31 UTC
        let (time, date) = dos_time(1_797_083_131_000);
        assert_eq!((time >> 11, time >> 5 & 63, (time & 31) * 2), (13, 45, 30));
        assert_eq!(
            (1980 + (date >> 9), date >> 5 & 15, date & 31),
            (2026, 12, 12)
        );
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(11_016), (2000, 2, 29));
        assert_eq!(dos_time(0), (0, 1 << 5 | 1), "before 1980: its first day");
        assert_eq!(dos_time(-1), (0, 1 << 5 | 1));
        assert_eq!(dos_time(i64::MAX).1 >> 9, 127, "past 2107: its last");
    }

    fn written(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(0);
        for (path, bytes) in entries {
            zip.add(path, bytes).unwrap();
        }
        zip.finish().unwrap()
    }

    fn read(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ReadError> {
        Ok(read_zip(zip)?
            .into_iter()
            .map(|entry| (entry.path, entry.bytes.to_vec()))
            .collect())
    }

    #[test]
    fn a_zip_reads_back_as_it_was_written() {
        let zip = written(&[("skill.json", b"{}"), ("files/größe.bin", &[0, 255, 7])]);
        assert_eq!(
            read(&zip).unwrap(),
            [
                ("skill.json".to_owned(), b"{}".to_vec()),
                ("files/größe.bin".to_owned(), vec![0, 255, 7]),
            ]
        );
        assert_eq!(read(&written(&[])).unwrap(), []);

        // a comment after the directory, as some tools write
        let mut commented = zip.clone();
        let comment_len = commented.len() - 2;
        commented[comment_len..].copy_from_slice(&7u16.to_le_bytes());
        commented.extend_from_slice(b"comment");
        assert_eq!(read(&commented).unwrap().len(), 2);
    }

    #[test]
    fn a_folder_entry_is_left_out() {
        let zip = written(&[("files/", b""), ("files/a.txt", b"a")]);
        assert_eq!(
            read(&zip).unwrap(),
            [("files/a.txt".to_owned(), b"a".to_vec())]
        );
    }

    #[test]
    fn a_zip_that_isnt_one_or_is_damaged_or_compressed_is_refused() {
        let zip = written(&[("a.txt", b"words")]);
        assert_eq!(read(b"").unwrap_err(), ReadError::NotZip);
        assert_eq!(read(b"{\"format\": 1}").unwrap_err(), ReadError::NotZip);
        assert_eq!(read(&zip[..zip.len() - 1]).unwrap_err(), ReadError::NotZip);

        let at = |zip: &[u8], what: &[u8]| zip.windows(what.len()).position(|w| w == what).unwrap();
        let mut flipped = zip.clone();
        let data = at(&flipped, b"words");
        flipped[data] = b'W';
        assert_eq!(read(&flipped).unwrap_err(), ReadError::Damaged, "its CRC");

        let mut deflated = zip.clone();
        let entry = at(&deflated, b"PK\x01\x02");
        deflated[entry + 10] = 8;
        assert_eq!(read(&deflated).unwrap_err(), ReadError::Unsupported);
        let mut encrypted = zip.clone();
        encrypted[entry + 8] |= 1;
        assert_eq!(read(&encrypted).unwrap_err(), ReadError::Unsupported);

        // offsets and sizes past the file's end, or that wrap around
        let local_offset: &[(usize, u32)] = &[(42, 0xFFFF_FFF0)];
        let sizes: &[(usize, u32)] = &[(20, 0x7FFF_FFFF), (24, 0x7FFF_FFFF)];
        let sizes_differ: &[(usize, u32)] = &[(20, 3)];
        for fields in [local_offset, sizes, sizes_differ] {
            let mut broken = zip.clone();
            for &(field, value) in fields {
                broken[entry + field..entry + field + 4].copy_from_slice(&value.to_le_bytes());
            }
            assert_eq!(read(&broken).unwrap_err(), ReadError::Damaged, "{fields:?}");
        }
        let mut long_name = zip.clone();
        long_name[entry + 28..entry + 30].copy_from_slice(&0xFFFFu16.to_le_bytes());
        assert_eq!(read(&long_name).unwrap_err(), ReadError::Damaged);
        let mut far = zip.clone();
        let end = far.len() - 22;
        far[end + 16..end + 20].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(read(&far).unwrap_err(), ReadError::Damaged);
        let mut zip64 = zip;
        zip64[end + 10..end + 12].copy_from_slice(&[0xFF, 0xFF]);
        assert_eq!(read(&zip64).unwrap_err(), ReadError::Unsupported);
    }

    /// A zip with one deflated entry of `bytes`, that says it holds `size`.
    fn deflated(path: &str, bytes: &[u8], size: usize) -> Vec<u8> {
        let mut packed = Vec::new();
        flate2::read::DeflateEncoder::new(bytes, flate2::Compression::default())
            .read_to_end(&mut packed)
            .unwrap();
        // written as a stored one, then said to be deflated
        let mut zip = written(&[(path, &packed)]);
        let entry = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        zip[entry + 10] = 8;
        zip[entry + 16..entry + 20].copy_from_slice(&crc32(bytes).to_le_bytes());
        zip[entry + 24..entry + 28].copy_from_slice(&u32::try_from(size).unwrap().to_le_bytes());
        zip
    }

    #[test]
    fn a_deflated_entry_is_read_and_never_past_what_is_allowed() {
        let words = b"words ".repeat(1000);
        let zip = deflated("a.txt", &words, words.len());
        let listed = list(&zip, 10).unwrap();
        assert_eq!(listed[0].path, "a.txt");
        assert_eq!(listed[0].read(6000).unwrap(), words);
        assert_eq!(listed[0].read(5999).unwrap_err(), ReadError::TooLarge);
        assert_eq!(list(&zip, 0).err(), Some(ReadError::TooLarge));
        // one that inflates to more than it says, or to less
        for size in [10, 7000] {
            let zip = deflated("a.txt", &words, size);
            let listed = list(&zip, 10).unwrap();
            assert_eq!(listed[0].read(1 << 20).unwrap_err(), ReadError::Damaged);
        }
    }

    #[test]
    fn a_zip_holds_each_entry_whole_and_a_directory_of_them() {
        let mut zip = ZipWriter::new(0);
        zip.add("skill.json", b"{}").unwrap();
        zip.add("files/größe.txt", b"words").unwrap();
        let bytes = zip.finish().unwrap();

        assert_eq!(&bytes[..4], b"PK\x03\x04");
        let end = &bytes[bytes.len() - 22..];
        assert_eq!(&end[..4], b"PK\x05\x06");
        assert_eq!(u16::from_le_bytes([end[10], end[11]]), 2, "entries");
        let name = "files/größe.txt".as_bytes();
        assert!(bytes.windows(name.len()).filter(|w| *w == name).count() == 2);
        assert!(bytes.windows(5).any(|w| w == b"words"));
    }
}
