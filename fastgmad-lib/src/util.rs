use std::io::{self, BufRead, Read, Result};

pub trait BufReadEx: BufRead {
	fn read_nul_str<'a>(&mut self, buf: &'a mut Vec<u8>, limit: usize) -> Result<&'a [u8]> {
		buf.clear();
		loop {
			let (done, used) = {
				let available = match self.fill_buf() {
					Ok(n) => n,
					Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
					Err(e) => return Err(e),
				};
				if available.is_empty() {
					return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "missing NUL terminator"));
				}
				match memchr::memchr(0, available) {
					Some(i) => {
						if buf.len().saturating_add(i) > limit {
							return Err(io::Error::new(io::ErrorKind::InvalidData, "NUL string exceeds size limit"));
						}
						buf.extend_from_slice(&available[..i]);
						(true, i + 1)
					}
					None => {
						if buf.len().saturating_add(available.len()) > limit {
							return Err(io::Error::new(io::ErrorKind::InvalidData, "NUL string exceeds size limit"));
						}
						buf.extend_from_slice(available);
						(false, available.len())
					}
				}
			};
			self.consume(used);
			if done {
				return Ok(buf);
			}
		}
	}

	fn skip_nul_str(&mut self, limit: usize) -> Result<()> {
		let mut seen = 0usize;
		loop {
			let (done, used) = {
				let available = match self.fill_buf() {
					Ok(n) => n,
					Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
					Err(e) => return Err(e),
				};
				if available.is_empty() {
					return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "missing NUL terminator"));
				}
				match memchr::memchr(0, available) {
					Some(i) => {
						if seen.saturating_add(i) > limit {
							return Err(io::Error::new(io::ErrorKind::InvalidData, "NUL string exceeds size limit"));
						}
						seen += i;
						(true, i + 1)
					}
					None => {
						if seen.saturating_add(available.len()) > limit {
							return Err(io::Error::new(io::ErrorKind::InvalidData, "NUL string exceeds size limit"));
						}
						seen += available.len();
						(false, available.len())
					}
				}
			};
			self.consume(used);
			if done {
				return Ok(());
			}
		}
	}
}

impl<R: BufRead + ?Sized> BufReadEx for R {}

pub trait ReadSkip: Read {
	fn skip(&mut self, bytes: u64) -> Result<()> {
		let n = std::io::copy(&mut self.take(bytes), &mut std::io::sink())?;
		if n != bytes {
			return Err(io::Error::new(
				io::ErrorKind::UnexpectedEof,
				format!("expected to skip {bytes} bytes, only got {n}"),
			));
		}
		Ok(())
	}
}

impl<R: Read + ?Sized> ReadSkip for R {}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	#[test]
	fn read_nul_str_rejects_missing_terminator() {
		let mut reader = Cursor::new(b"no terminator".to_vec());
		let mut buf = Vec::new();
		let error = reader.read_nul_str(&mut buf, 64).unwrap_err();
		assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
	}

	#[test]
	fn read_nul_str_enforces_limit() {
		let mut reader = Cursor::new(b"toolong\0".to_vec());
		let mut buf = Vec::new();
		let error = reader.read_nul_str(&mut buf, 3).unwrap_err();
		assert_eq!(error.kind(), io::ErrorKind::InvalidData);
	}

	#[test]
	fn skip_nul_str_rejects_missing_terminator_and_over_limit() {
		let mut reader = Cursor::new(b"no terminator".to_vec());
		assert_eq!(reader.skip_nul_str(64).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);

		let mut reader = Cursor::new(b"toolong\0".to_vec());
		assert_eq!(reader.skip_nul_str(3).unwrap_err().kind(), io::ErrorKind::InvalidData);
	}
}
