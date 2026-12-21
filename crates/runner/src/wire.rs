//! Newline-delimited framing with a hard line size limit.

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

/// Default maximum size of one JSON-RPC line (1 MiB).
pub const MAX_LINE_BYTES: usize = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Eof,
    /// The line exceeded the limit; the stream cannot be resynchronised.
    TooLong,
    Data(Vec<u8>),
}

/// Reads one LF-terminated line without ever buffering more than `max` bytes.
pub async fn read_line_limited<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> std::io::Result<Line> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            // A partial line at EOF is dropped: it was never completed.
            return Ok(Line::Eof);
        }
        match available.iter().position(|b| *b == b'\n') {
            Some(pos) => {
                if line.len() + pos > max {
                    return Ok(Line::TooLong);
                }
                line.extend_from_slice(&available[..pos]);
                reader.consume(pos + 1);
                return Ok(Line::Data(line));
            }
            None => {
                let len = available.len();
                if line.len() + len > max {
                    return Ok(Line::TooLong);
                }
                line.extend_from_slice(available);
                reader.consume(len);
            }
        }
    }
}

pub async fn write_line<W: AsyncWrite + Unpin>(writer: &mut W, line: &str) -> std::io::Result<()> {
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await
}

pub fn encode(value: &Value) -> String {
    // Value serialisation cannot fail.
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn reads_lines_and_eof() {
        let mut r = BufReader::new(&b"abc\ndef\n"[..]);
        assert_eq!(
            read_line_limited(&mut r, 10).await.unwrap(),
            Line::Data(b"abc".to_vec())
        );
        assert_eq!(
            read_line_limited(&mut r, 10).await.unwrap(),
            Line::Data(b"def".to_vec())
        );
        assert_eq!(read_line_limited(&mut r, 10).await.unwrap(), Line::Eof);
    }

    #[tokio::test]
    async fn rejects_oversized_line_without_buffering_it() {
        let data = vec![b'x'; 5000];
        let mut r = BufReader::with_capacity(64, &data[..]);
        assert_eq!(read_line_limited(&mut r, 100).await.unwrap(), Line::TooLong);
    }

    #[tokio::test]
    async fn line_exactly_at_limit_is_accepted() {
        let mut r = BufReader::new(&b"abcd\n"[..]);
        assert_eq!(
            read_line_limited(&mut r, 4).await.unwrap(),
            Line::Data(b"abcd".to_vec())
        );
        let mut r = BufReader::new(&b"abcde\n"[..]);
        assert_eq!(read_line_limited(&mut r, 4).await.unwrap(), Line::TooLong);
    }
}
