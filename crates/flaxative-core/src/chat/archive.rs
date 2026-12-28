//! Bounded reading of small, untrusted ZIP archives. Nothing is extracted to disk; whether a
//! name is acceptable, and whether the archive can be trusted, is up to the caller.
use std::io::{Read, Seek, SeekFrom};

use zip::ZipArchive;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Archive exceeds its limits")]
    Limit,
    #[error("Invalid or unsupported ZIP")]
    Zip,
    #[error("Archived file does not match its metadata")]
    Integrity,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Bytes of the archive itself.
    pub archive: u64,
    pub entries: usize,
    /// Bytes of all entries together, once inflated.
    pub unpacked: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
}

pub struct Archive<R> {
    zip: ZipArchive<R>,
    entries: Vec<Entry>,
}

impl<R: Read + Seek> Archive<R> {
    /// Checks every central record before anything is inflated. `check` gets each entry's
    /// name and inflated size, and its error refuses the archive.
    ///
    /// # Errors
    ///
    /// [`Error::Limit`] past `limits`, [`Error::Zip`] for anything but a plain archive of
    /// uniquely named, unencrypted files, or the error of `check`.
    pub fn open(
        mut reader: R,
        limits: Limits,
        mut check: impl FnMut(&str, u64) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let count = entry_count(&mut reader, limits)?;
        let mut archive = Self {
            zip: ZipArchive::new(reader).map_err(|_| Error::Zip)?,
            entries: Vec::with_capacity(count),
        };
        if archive.zip.offset() != 0
            || archive.zip.len() != count
            || archive.zip.has_duplicate_names()
        {
            return Err(Error::Zip);
        }
        archive
            .zip
            .validate_header_consistency()
            .map_err(|_| Error::Zip)?;
        // ZipArchive::decompressed_size returns None for archives with data descriptors.
        let mut left = limits.unpacked;
        for index in 0..count {
            let file = archive.zip.by_index_data(index).map_err(|_| Error::Zip)?;
            let name = file.name().map_err(|_| Error::Zip)?;
            if !file.is_file() || file.encrypted() || name.as_bytes() != file.name_raw() {
                return Err(Error::Zip);
            }
            let size = file.size();
            check(&name, size)?;
            left = left.checked_sub(size).ok_or(Error::Limit)?;
            archive.entries.push(Entry {
                name: name.into_owned(),
                size,
            });
        }
        Ok(archive)
    }

    /// The files in the archive's order; [`Self::read`] takes an index into this.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// One file's bytes, with its size and CRC checked.
    ///
    /// # Errors
    ///
    /// [`Error::Integrity`] when the bytes do not match the record, [`Error::Zip`] when the
    /// entry cannot be opened.
    pub fn read(&mut self, index: usize) -> Result<Vec<u8>, Error> {
        let mut file = self.zip.by_index(index).map_err(|_| Error::Zip)?;
        let size = usize::try_from(file.size()).map_err(|_| Error::Limit)?;
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes).map_err(|_| Error::Integrity)?;
        // A further read at EOF triggers the library's CRC check, including for empty files.
        if file.read(&mut [0]).map_err(|_| Error::Integrity)? != 0 {
            return Err(Error::Integrity);
        }
        Ok(bytes)
    }
}

// Only single-disk, comment-free classic ZIPs are accepted, so the entry count can be bounded
// before ZipArchive allocates its index.
fn entry_count<R: Read + Seek>(reader: &mut R, limits: Limits) -> Result<usize, Error> {
    const FOOTER: usize = 22;
    const ZIP64_LOCATOR: usize = 20;
    const TAIL: u64 = (FOOTER + ZIP64_LOCATOR) as u64;
    let len = reader.seek(SeekFrom::End(0)).map_err(|_| Error::Zip)?;
    if len > limits.archive {
        return Err(Error::Limit);
    }
    let mut tail = Vec::new();
    reader
        .seek(SeekFrom::Start(len.saturating_sub(TAIL)))
        .and_then(|_| reader.by_ref().take(TAIL).read_to_end(&mut tail))
        .and_then(|_| reader.rewind())
        .map_err(|_| Error::Zip)?;
    let (before, footer) = tail.split_last_chunk::<FOOTER>().ok_or(Error::Zip)?;
    if !footer.starts_with(b"PK\x05\x06\0\0\0\0")
        || footer[20..] != [0, 0]
        || footer[8..10] != footer[10..12]
        || before.len() == ZIP64_LOCATOR && before.starts_with(b"PK\x06\x07")
    {
        return Err(Error::Zip);
    }
    let count = usize::from(u16::from_le_bytes([footer[10], footer[11]]));
    if count > limits.entries {
        return Err(Error::Limit);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::{self, Cursor, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    const LIMITS: Limits = Limits {
        archive: 1 << 20,
        entries: 8,
        unpacked: 1 << 20,
    };
    const FILES: [(&str, &[u8]); 3] = [
        ("dir/a", b"payload"),
        ("dir/b", b""),
        ("c", b"more payload"),
    ];

    fn pack(files: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let mut zip = ZipWriter::new_stream(Vec::new());
        let options = SimpleFileOptions::default().compression_method(method);
        for &(name, bytes) in files {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn open(data: &[u8], limits: Limits) -> Result<Archive<Cursor<&[u8]>>, Error> {
        Archive::open(Cursor::new(data), limits, |_, _| Ok(()))
    }

    #[test]
    fn reads_every_entry_stored_and_deflated() {
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let data = pack(&FILES, method);
            let mut archive = open(&data, LIMITS).unwrap();
            assert_eq!(archive.entries().len(), FILES.len());
            for (index, (name, bytes)) in FILES.into_iter().enumerate() {
                let entry = &archive.entries()[index];
                assert_eq!(entry.name, name);
                assert_eq!(entry.size, bytes.len() as u64);
                assert_eq!(archive.read(index).unwrap(), bytes);
            }
            assert_eq!(archive.read(FILES.len()).err(), Some(Error::Zip));
        }
    }

    #[test]
    fn each_limit_holds_at_its_boundary() {
        let data = pack(&FILES, CompressionMethod::Deflated);
        let exact = Limits {
            archive: data.len() as u64,
            entries: FILES.len(),
            unpacked: FILES.iter().map(|(_, bytes)| bytes.len() as u64).sum(),
        };
        assert!(open(&data, exact).is_ok());
        for limits in [
            Limits {
                archive: exact.archive - 1,
                ..exact
            },
            Limits {
                entries: exact.entries - 1,
                ..exact
            },
            Limits {
                unpacked: exact.unpacked - 1,
                ..exact
            },
        ] {
            assert_eq!(open(&data, limits).err(), Some(Error::Limit));
        }
    }

    #[test]
    fn a_false_entry_count_is_refused() {
        let good = pack(&FILES, CompressionMethod::Stored);
        let counts = good.len() - 14;
        for (count, error) in [(u16::MAX, Error::Limit), (1, Error::Zip)] {
            let mut data = good.clone();
            data[counts..counts + 2].copy_from_slice(&count.to_le_bytes());
            data[counts + 2..counts + 4].copy_from_slice(&count.to_le_bytes());
            assert_eq!(open(&data, LIMITS).err(), Some(error));
        }
    }

    #[test]
    fn damaged_bytes_fail_the_crc() {
        let mut data = pack(&FILES[..1], CompressionMethod::Stored);
        let at = data.windows(7).position(|w| w == b"payload").unwrap();
        data[at] ^= 1;
        let mut archive = open(&data, LIMITS).unwrap();
        assert_eq!(archive.read(0).err(), Some(Error::Integrity));
    }

    #[test]
    fn anything_around_the_archive_is_refused() {
        let good = pack(&FILES, CompressionMethod::Stored);
        let footer = good.len() - 22;
        let prefixed = [b"MZ".as_slice(), &good].concat();
        let trailing = [good.as_slice(), b"\0"].concat();
        let mut commented = trailing.clone();
        commented[footer + 20] = 1;
        let locator = [&good[..footer], b"PK\x06\x07", &[0; 16], &good[footer..]].concat();
        let cut = good[..good.len() - 1].to_vec();
        for data in [prefixed, trailing, commented, locator, cut, Vec::new()] {
            assert_eq!(open(&data, LIMITS).err(), Some(Error::Zip));
        }
    }

    #[test]
    fn duplicate_and_encrypted_entries_are_refused() {
        let mut duplicate = pack(&FILES, CompressionMethod::Stored);
        while let Some(i) = duplicate.windows(5).position(|w| w == b"dir/b") {
            duplicate[i + 4] = b'a';
        }
        assert_eq!(open(&duplicate, LIMITS).err(), Some(Error::Zip));
        let mut encrypted = pack(&FILES[..1], CompressionMethod::Stored);
        let central = encrypted
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .unwrap();
        encrypted[6] |= 1;
        encrypted[central + 8] |= 1;
        assert_eq!(open(&encrypted, LIMITS).err(), Some(Error::Zip));
    }

    #[test]
    fn the_caller_sees_every_entry_and_can_refuse_it() {
        let data = pack(&FILES, CompressionMethod::Deflated);
        for error in [Error::Limit, Error::Zip] {
            let mut seen = Vec::new();
            let result = Archive::open(Cursor::new(&data), LIMITS, |name, size| {
                seen.push((name.to_owned(), size));
                if name == "c" { Err(error) } else { Ok(()) }
            });
            assert_eq!(result.err(), Some(error));
            let expected = FILES.map(|(name, bytes)| (name.to_owned(), bytes.len() as u64));
            assert_eq!(seen, expected);
        }
    }

    struct Breakable<'a> {
        data: Cursor<&'a [u8]>,
        broken: &'a Cell<bool>,
    }

    impl Read for Breakable<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.broken.get() {
                return Err(io::Error::other("broken"));
            }
            self.data.read(buf)
        }
    }

    impl Seek for Breakable<'_> {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.data.seek(to)
        }
    }

    #[test]
    fn a_failing_reader_is_an_error() {
        let data = pack(&FILES, CompressionMethod::Stored);
        let broken = Cell::new(false);
        let reader = || Breakable {
            data: Cursor::new(data.as_slice()),
            broken: &broken,
        };
        let mut archive = Archive::open(reader(), LIMITS, |_, _| Ok(())).unwrap();
        assert_eq!(archive.read(0).unwrap(), b"payload");
        broken.set(true);
        assert!(archive.read(2).is_err());
        let reopened = Archive::open(reader(), LIMITS, |_, _| Ok(()));
        assert_eq!(reopened.err(), Some(Error::Zip));
    }
}
