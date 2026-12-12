//! A zip file, written whole in memory: each entry stored as it is, not compressed, with a
//! UTF-8 name. Enough for an export, which any unzip tool and file manager opens, without a
//! crate for it. Entries are small (a skill's files are at most 32 MB together), so there is no
//! zip64.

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
fn civil_date(days: i64) -> (i64, i64, i64) {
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
