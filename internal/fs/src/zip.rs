//! A reader for zip archives. This does what esbuild uses Go's "archive/zip"
//! package for: list the files in an archive and read one of them into
//! memory. The DEFLATE decompressor is the "miniz_oxide" crate.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;

use crate::{lock, Error};

const FILE_HEADER_SIGNATURE: u32 = 0x04034b50;
const DIRECTORY_HEADER_SIGNATURE: u32 = 0x02014b50;
const DIRECTORY_END_SIGNATURE: u32 = 0x06054b50;
const DIRECTORY64_LOC_SIGNATURE: u32 = 0x07064b50;
const DIRECTORY64_END_SIGNATURE: u32 = 0x06064b50;

const FILE_HEADER_LEN: usize = 30;
const DIRECTORY_HEADER_LEN: usize = 46;
const DIRECTORY_END_LEN: usize = 22;
const DIRECTORY64_LOC_LEN: usize = 20;
const DIRECTORY64_END_LEN: usize = 56;

const ZIP64_EXTRA_ID: u16 = 0x0001;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

const CREATOR_FAT: u16 = 0;
const CREATOR_UNIX: u16 = 3;
const CREATOR_NTFS: u16 = 11;
const CREATOR_VFAT: u16 = 14;
const CREATOR_MACOSX: u16 = 19;

pub(crate) struct ZipEntry {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    header_offset: u64,
}

pub(crate) struct ZipReader {
    file: Mutex<File>,
    base_offset: u64,
    pub(crate) files: Vec<ZipEntry>,
}

// These are the error messages that Go uses
fn format_error() -> Error {
    Error::Other("zip: not a valid zip file".to_string())
}

fn io_error(err: std::io::Error) -> Error {
    if err.kind() == std::io::ErrorKind::UnexpectedEof {
        return Error::Other("unexpected EOF".to_string());
    }
    Error::from_io(&err)
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn read_at(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = vec![0u8; len];
    file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
    file.read_exact(&mut bytes).map_err(io_error)?;
    Ok(bytes)
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut j = 0;
        while j < 8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB88320 } else { crc >> 1 };
            j += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc = CRC32_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

// Finds the "end of central directory" record, which is at the end of the
// file followed by a comment that can be up to 64kb long
fn find_directory_end(file: &mut File, size: u64) -> Result<(Vec<u8>, u64), Error> {
    for block_len in [1024u64, 65 * 1024] {
        let block_len = block_len.min(size);
        let block = read_at(file, size - block_len, block_len as usize)?;
        let mut i = block.len() as isize - DIRECTORY_END_LEN as isize;
        while i >= 0 {
            let at = i as usize;
            if u32_at(&block, at) == DIRECTORY_END_SIGNATURE {
                // The comment has to fit in what's left of the file
                let comment_len = u16_at(&block, at + DIRECTORY_END_LEN - 2) as usize;
                if at + DIRECTORY_END_LEN + comment_len <= block.len() {
                    return Ok((block[at..at + DIRECTORY_END_LEN].to_vec(), size - block_len + at as u64));
                }
            }
            i -= 1;
        }
        if block_len == size {
            break;
        }
    }
    Err(format_error())
}

pub(crate) fn open_reader(path: &str) -> Result<ZipReader, Error> {
    let mut file = File::open(path).map_err(|err| Error::path_error("open", path, &err))?;
    let size = file.metadata().map_err(|err| Error::path_error("stat", path, &err))?.len();

    let (end, end_offset) = find_directory_end(&mut file, size)?;
    let mut entry_count = u16_at(&end, 10) as u64;
    let mut directory_size = u32_at(&end, 12) as u64;
    let mut directory_offset = u32_at(&end, 16) as u64;

    // These values mean that the archive is in the zip64 format, where the
    // real values are in another record that comes before this one
    if entry_count == 0xFFFF || directory_size == 0xFFFFFFFF || directory_offset == 0xFFFFFFFF {
        if end_offset < DIRECTORY64_LOC_LEN as u64 {
            return Err(format_error());
        }
        let locator = read_at(&mut file, end_offset - DIRECTORY64_LOC_LEN as u64, DIRECTORY64_LOC_LEN)?;
        if u32_at(&locator, 0) == DIRECTORY64_LOC_SIGNATURE {
            let end64 = read_at(&mut file, u64_at(&locator, 8), DIRECTORY64_END_LEN)?;
            if u32_at(&end64, 0) != DIRECTORY64_END_SIGNATURE {
                return Err(format_error());
            }
            entry_count = u64_at(&end64, 32);
            directory_size = u64_at(&end64, 40);
            directory_offset = u64_at(&end64, 48);
        }
    }

    // An archive can have other data in front of it (e.g. a self-extracting
    // executable), in which case all offsets are relative to where it starts
    let mut base_offset = 0;
    if directory_size > size || directory_offset > size {
        return Err(format_error());
    }
    let starts_with_directory_header = |file: &mut File, offset: u64| {
        directory_size == 0
            || read_at(file, offset, 4).is_ok_and(|bytes| u32_at(&bytes, 0) == DIRECTORY_HEADER_SIGNATURE)
    };
    if !starts_with_directory_header(&mut file, directory_offset) {
        if let Some(offset) = end_offset.checked_sub(directory_size).and_then(|x| x.checked_sub(directory_offset)) {
            if starts_with_directory_header(&mut file, directory_offset + offset) {
                base_offset = offset;
            }
        }
    }

    let directory = read_at(&mut file, base_offset + directory_offset, directory_size as usize)?;
    let mut files = Vec::new();
    let mut at = 0;
    while files.len() < entry_count as usize {
        if at + DIRECTORY_HEADER_LEN > directory.len() || u32_at(&directory, at) != DIRECTORY_HEADER_SIGNATURE {
            return Err(format_error());
        }
        let header = &directory[at..at + DIRECTORY_HEADER_LEN];
        let creator_version = u16_at(header, 4);
        let method = u16_at(header, 10);
        let crc32 = u32_at(header, 16);
        let mut compressed_size = u32_at(header, 20) as u64;
        let mut uncompressed_size = u32_at(header, 24) as u64;
        let name_len = u16_at(header, 28) as usize;
        let extra_len = u16_at(header, 30) as usize;
        let comment_len = u16_at(header, 32) as usize;
        let external_attrs = u32_at(header, 38);
        let mut header_offset = u32_at(header, 42) as u64;
        at += DIRECTORY_HEADER_LEN;

        if at + name_len + extra_len + comment_len > directory.len() {
            return Err(format_error());
        }
        let name = String::from_utf8_lossy(&directory[at..at + name_len]).into_owned();
        let mut extra = &directory[at + name_len..at + name_len + extra_len];
        at += name_len + extra_len + comment_len;

        // Sizes and offsets that don't fit in 32 bits are in an extra field,
        // in this order, but only the ones that don't fit are present
        while extra.len() >= 4 {
            let field_id = u16_at(extra, 0);
            let field_len = u16_at(extra, 2) as usize;
            if extra.len() < 4 + field_len {
                break;
            }
            let mut field = &extra[4..4 + field_len];
            extra = &extra[4 + field_len..];
            if field_id != ZIP64_EXTRA_ID {
                continue;
            }
            for value in [&mut uncompressed_size, &mut compressed_size, &mut header_offset] {
                if *value == 0xFFFFFFFF {
                    if field.len() < 8 {
                        return Err(format_error());
                    }
                    *value = u64_at(field, 0);
                    field = &field[8..];
                }
            }
        }

        // This is how Go's "FileHeader.Mode()" decides if an entry is a directory
        let is_dir = name.ends_with('/')
            || match creator_version >> 8 {
                CREATOR_UNIX | CREATOR_MACOSX => (external_attrs >> 16) & 0xF000 == 0x4000,
                CREATOR_FAT | CREATOR_NTFS | CREATOR_VFAT => external_attrs & 0x10 != 0,
                _ => false,
            };

        files.push(ZipEntry { name, is_dir, method, crc32, compressed_size, uncompressed_size, header_offset });
    }

    Ok(ZipReader { file: Mutex::new(file), base_offset, files })
}

impl ZipReader {
    /// Reads and decompresses a whole file, and checks its checksum
    pub(crate) fn read(&self, entry: &ZipEntry) -> Result<Vec<u8>, Error> {
        let compressed = {
            let mut file = lock(&self.file);
            let header_offset = self.base_offset + entry.header_offset;
            let header = read_at(&mut file, header_offset, FILE_HEADER_LEN)?;
            if u32_at(&header, 0) != FILE_HEADER_SIGNATURE {
                return Err(format_error());
            }
            let body_offset =
                header_offset + (FILE_HEADER_LEN + u16_at(&header, 26) as usize + u16_at(&header, 28) as usize) as u64;
            read_at(&mut file, body_offset, entry.compressed_size as usize)?
        };

        let contents = match entry.method {
            METHOD_STORE => compressed,
            METHOD_DEFLATE => {
                let limit = entry.uncompressed_size as usize;
                miniz_oxide::inflate::decompress_to_vec_with_limit(&compressed, limit).map_err(|err| {
                    if matches!(err.status, miniz_oxide::inflate::TINFLStatus::HasMoreOutput) {
                        // There is more data than the archive said there would be
                        return format_error();
                    }
                    Error::Other("flate: corrupt input".to_string())
                })?
            }
            _ => return Err(Error::Other("zip: unsupported compression algorithm".to_string())),
        };

        if contents.len() as u64 != entry.uncompressed_size {
            return Err(Error::Other("unexpected EOF".to_string()));
        }
        if entry.crc32 != 0 && crc32(&contents) != entry.crc32 {
            return Err(Error::Other("zip: checksum error".to_string()));
        }
        Ok(contents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF43926);
        assert_eq!(crc32(b""), 0);
    }
}
