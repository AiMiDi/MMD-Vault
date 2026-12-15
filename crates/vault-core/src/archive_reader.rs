use crate::cas::CasStore;
use crate::db::VaultDb;
use crate::error::{VaultError, VaultResult};
use crate::models::{CompressionKind, FileLayoutRecord, LayoutKind};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::PathBuf;

const IO_BUF_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ArchivedFileHandle {
    pub file_hash: String,
    pub raw_size: u64,
    pub layout_kind: LayoutKind,
    blob_path: PathBuf,
    compression: CompressionKind,
}

impl ArchivedFileHandle {
    /// Reads the entire archived file into memory from CAS (completely independent of workspace disk).
    pub fn read_all(&self) -> VaultResult<Vec<u8>> {
        match self.layout_kind {
            LayoutKind::WholeBlob => {
                let file = File::open(&self.blob_path)?;
                let mut out = Vec::with_capacity(self.raw_size.min(64 * 1024 * 1024) as usize);
                match self.compression {
                    CompressionKind::Zstd => {
                        let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                            IO_BUF_SIZE,
                            file,
                        ))?;
                        dec.read_to_end(&mut out)?;
                    }
                    CompressionKind::None => {
                        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                        reader.read_to_end(&mut out)?;
                    }
                }
                Ok(out)
            }
            LayoutKind::Chunked => Err(VaultError::InvalidArgument(
                "Chunked layout reader is reserved for M3".to_string(),
            )),
        }
    }

    /// Reads an exact inclusive byte range `[start, end_inclusive]` from the archived file.
    /// Uses direct seeking for uncompressed blobs and bounded streaming skip for zstd blobs.
    pub fn read_range(&self, start: u64, end_inclusive: u64) -> VaultResult<Vec<u8>> {
        if self.raw_size == 0 {
            return Ok(Vec::new());
        }
        if start > end_inclusive || end_inclusive >= self.raw_size {
            return Err(VaultError::InvalidArgument(format!(
                "Invalid byte range {start}-{end_inclusive} for size {}",
                self.raw_size
            )));
        }
        let wanted = (end_inclusive - start + 1) as usize;

        match self.layout_kind {
            LayoutKind::WholeBlob => match self.compression {
                CompressionKind::None => {
                    use std::io::{Seek, SeekFrom};
                    let mut file = File::open(&self.blob_path)?;
                    file.seek(SeekFrom::Start(start))?;
                    let mut buf = vec![0u8; wanted];
                    file.read_exact(&mut buf)?;
                    Ok(buf)
                }
                CompressionKind::Zstd => {
                    let file = File::open(&self.blob_path)?;
                    let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                        IO_BUF_SIZE,
                        file,
                    ))?;
                    skip_exact_bytes(&mut dec, start)?;
                    let mut buf = vec![0u8; wanted];
                    dec.read_exact(&mut buf)?;
                    Ok(buf)
                }
            },
            LayoutKind::Chunked => Err(VaultError::InvalidArgument(
                "Chunked layout reader is reserved for M3".to_string(),
            )),
        }
    }

    /// Streams the full archived file to `writer` while computing and verifying its BLAKE3 hash.
    /// Returns `(bytes_written, blake3_hex)`.
    pub fn stream_to_writer<W: Write>(&self, writer: &mut W) -> VaultResult<(u64, String)> {
        match self.layout_kind {
            LayoutKind::WholeBlob => {
                let file = File::open(&self.blob_path)?;
                let mut hasher = blake3::Hasher::new();
                let mut buf = [0u8; IO_BUF_SIZE];
                let mut total: u64 = 0;

                match self.compression {
                    CompressionKind::Zstd => {
                        let mut dec = zstd::stream::read::Decoder::new(BufReader::with_capacity(
                            IO_BUF_SIZE,
                            file,
                        ))?;
                        loop {
                            let n = dec.read(&mut buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&buf[..n]);
                            writer.write_all(&buf[..n])?;
                            total += n as u64;
                        }
                    }
                    CompressionKind::None => {
                        let mut reader = BufReader::with_capacity(IO_BUF_SIZE, file);
                        loop {
                            let n = reader.read(&mut buf)?;
                            if n == 0 {
                                break;
                            }
                            hasher.update(&buf[..n]);
                            writer.write_all(&buf[..n])?;
                            total += n as u64;
                        }
                    }
                }

                let actual = hasher.finalize().to_hex().to_string();
                if actual != self.file_hash {
                    return Err(VaultError::IntegrityMismatch {
                        hash: self.file_hash.clone(),
                        actual,
                    });
                }
                Ok((total, actual))
            }
            LayoutKind::Chunked => Err(VaultError::InvalidArgument(
                "Chunked layout reader is reserved for M3".to_string(),
            )),
        }
    }
}

/// Resolves and opens an archived file strictly from CAS using `file_layouts` (M3 isolation boundary).
/// Never falls back to mutable workspace files on disk.
pub fn open_archived_file(
    db: &VaultDb,
    cas: &CasStore,
    file_hash: &str,
) -> VaultResult<ArchivedFileHandle> {
    let hash_lower = file_hash.trim().to_ascii_lowercase();
    let layout: Option<FileLayoutRecord> = db.get_file_layout(&hash_lower)?;

    if let Some(l) = layout {
        match l.layout_kind {
            LayoutKind::WholeBlob => {
                let blob_hash = l
                    .legacy_blob_hash
                    .as_deref()
                    .unwrap_or(&l.file_hash)
                    .to_string();
                let (blob_path, compression) = resolve_blob_on_disk(db, cas, &blob_hash)?;
                return Ok(ArchivedFileHandle {
                    file_hash: hash_lower,
                    raw_size: l.raw_size,
                    layout_kind: LayoutKind::WholeBlob,
                    blob_path,
                    compression,
                });
            }
            LayoutKind::Chunked => {
                return Err(VaultError::InvalidArgument(format!(
                    "Chunked layout for {} requires M3 reader",
                    hash_lower
                )));
            }
        }
    }

    // Legacy fallback if file_layouts row was absent but blob exists in CAS
    let (blob_path, compression) = resolve_blob_on_disk(db, cas, &hash_lower)?;
    let raw_size = if let Some(b) = db.get_blob(&hash_lower)? {
        b.raw_size
    } else {
        cas.read_blob_bytes(&hash_lower, Some(compression))?.len() as u64
    };
    Ok(ArchivedFileHandle {
        file_hash: hash_lower,
        raw_size,
        layout_kind: LayoutKind::WholeBlob,
        blob_path,
        compression,
    })
}

/// Checks whether an archived file is physically readable from CAS (independent of workspace disk).
pub fn is_archived_file_available(db: &VaultDb, cas: &CasStore, file_hash: &str) -> bool {
    open_archived_file(db, cas, file_hash).is_ok()
}

fn resolve_blob_on_disk(
    db: &VaultDb,
    cas: &CasStore,
    blob_hash: &str,
) -> VaultResult<(PathBuf, CompressionKind)> {
    if let Some(blob) = db.get_blob(blob_hash)? {
        let p = cas.blob_path(blob_hash, blob.compression)?;
        if p.is_file() {
            return Ok((p, blob.compression));
        }
    }
    if let Some((p, comp, _)) = cas.locate_existing_blob(blob_hash)? {
        return Ok((p, comp));
    }
    let expected = cas.blob_path(blob_hash, CompressionKind::Zstd)?;
    Err(VaultError::BlobMissing {
        hash: blob_hash.to_string(),
        path: expected,
    })
}

fn skip_exact_bytes<R: Read>(reader: &mut R, mut to_skip: u64) -> VaultResult<()> {
    let mut scratch = [0u8; IO_BUF_SIZE];
    while to_skip > 0 {
        let want = (to_skip as usize).min(scratch.len());
        let n = reader.read(&mut scratch[..want])?;
        if n == 0 {
            return Err(VaultError::InvalidArgument(
                "Unexpected EOF while seeking in compressed blob".to_string(),
            ));
        }
        to_skip -= n as u64;
    }
    Ok(())
}
