//! Little-endian binary encoding for the cache files: counted UTF-8
//! strings and length-checked reads. Readers reject anything malformed with
//! `InvalidData` instead of panicking or allocating wildly: cache files are
//! untrusted input.

use std::io;

/// Longest string a reader accepts.
const MAX_STR: usize = 1 << 16;

pub fn put_u32(b: &mut Vec<u8>, n: usize) {
    b.extend_from_slice(&u32::try_from(n).expect("count fits in u32").to_le_bytes());
}

pub fn put_str(b: &mut Vec<u8>, s: &str) {
    put_u32(b, s.len());
    b.extend_from_slice(s.as_bytes());
}

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(invalid("truncated"));
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("take returned N bytes"))
    }

    pub fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// A count of records that are each at least `min_record` bytes; rejects
    /// counts the remaining bytes cannot hold, so a corrupt file can't make
    /// us allocate wildly.
    pub fn count(&mut self, min_record: usize) -> io::Result<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min_record) > self.0.len() {
            return Err(invalid("bad count"));
        }
        Ok(n)
    }

    pub fn str(&mut self) -> io::Result<&'a str> {
        let len = self.u32()? as usize;
        if len > MAX_STR {
            return Err(invalid("string too long"));
        }
        std::str::from_utf8(self.take(len)?).map_err(|_| invalid("bad UTF-8"))
    }
}

pub fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}
