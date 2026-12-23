//! What an agent's CLI gives to `yard hook event`.

use std::io::Read;

pub const MAX_STDIN_BYTES: usize = 16 << 20;

/// Reads stdin with a size cap. Over the cap is an error, not a truncation.
pub fn read_stdin_capped(mut input: impl Read) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    (&mut input)
        .take(MAX_STDIN_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("could not read hook input: {e}"))?;
    if buf.len() > MAX_STDIN_BYTES {
        return Err("hook input is too large".into());
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_stdin_is_an_error() {
        let big = std::io::repeat(b'a').take(MAX_STDIN_BYTES as u64 + 10);
        assert!(read_stdin_capped(big).is_err());
        assert_eq!(read_stdin_capped(&b"abc"[..]).unwrap(), b"abc");
    }
}
