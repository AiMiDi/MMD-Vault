use axum::body::{Body, Bytes};
use futures_core::Stream;
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::sync::mpsc;

const STREAM_CHUNK_SIZE: usize = 256 * 1024;
const STREAM_CHANNEL_CAPACITY: usize = 4; // Strictly caps in-flight RAM at ~1 MiB per concurrent stream!

struct MpscByteStream {
    rx: mpsc::Receiver<Result<Bytes, io::Error>>,
}

impl Stream for MpscByteStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

/// Converts any blocking `std::io::Read + Send + 'static` source (such as `ArchivedStreamReader`
/// covering either `WholeBlob` or `Chunked` CAS layouts, or a ZIP64 export file on disk)
/// into a bounded-memory streaming Axum `Body` (~1 MiB peak RAM regardless of multi-GB payload size!).
pub fn body_from_blocking_reader<R>(mut reader: R) -> Body
where
    R: Read + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<Result<Bytes, io::Error>>(STREAM_CHANNEL_CAPACITY);
    tokio::task::spawn_blocking(move || {
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = Bytes::copy_from_slice(&buf[..n]);
                    if tx.blocking_send(Ok(chunk)).is_err() {
                        // Downstream client cancelled / disconnected
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.blocking_send(Err(err));
                    break;
                }
            }
        }
    });
    Body::from_stream(MpscByteStream { rx })
}

/// Streams a file on disk into an Axum `Body` using bounded 256 KiB chunks.
pub fn body_from_disk_file(path: PathBuf) -> Result<Body, io::Error> {
    let file = File::open(path)?;
    Ok(body_from_blocking_reader(file))
}
