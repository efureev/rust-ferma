//! Little-endian primitives and frames: `u32 length | u16 type | payload`.

use std::fmt;

/// Largest frame accepted; a full 500x200 screen with full tables is far below.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoError {
    Truncated,
    BadUtf8,
    UnknownType(u16),
    BadValue,
    TooLarge(usize),
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoError::Truncated => write!(f, "truncated message"),
            ProtoError::BadUtf8 => write!(f, "invalid UTF-8 in message"),
            ProtoError::UnknownType(t) => write!(f, "unknown message type {t}"),
            ProtoError::BadValue => write!(f, "invalid value in message"),
            ProtoError::TooLarge(n) => write!(f, "frame of {n} bytes is too large"),
        }
    }
}

impl std::error::Error for ProtoError {}

impl From<ProtoError> for std::io::Error {
    fn from(e: ProtoError) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, e)
    }
}

pub type Result<T> = std::result::Result<T, ProtoError>;

/// Reads primitives from a payload without copying.
pub struct Dec<'a> {
    b: &'a [u8],
}

impl<'a> Dec<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Dec { b }
    }

    pub fn raw(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.b.len() < n {
            return Err(ProtoError::Truncated);
        }
        let (head, tail) = self.b.split_at(n);
        self.b = tail;
        Ok(head)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.raw(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.raw(2)?.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.raw(4)?.try_into().unwrap()))
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.raw(4)?.try_into().unwrap()))
    }

    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.raw(8)?.try_into().unwrap()))
    }

    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    /// `u32` length, then bytes.
    pub fn bytes(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.raw(n)
    }

    pub fn str(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| ProtoError::BadUtf8)
    }

    /// `u16` length, then UTF-8.
    pub fn short_str(&mut self) -> Result<&'a str> {
        let n = self.u16()? as usize;
        std::str::from_utf8(self.raw(n)?).map_err(|_| ProtoError::BadUtf8)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.b)
    }

    pub fn is_empty(&self) -> bool {
        self.b.is_empty()
    }
}

#[inline]
pub fn put_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

#[inline]
pub fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[inline]
pub fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[inline]
pub fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[inline]
pub fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    put_u32(out, b.len() as u32);
    out.extend_from_slice(b);
}

pub fn put_str(out: &mut Vec<u8>, s: &str) {
    put_bytes(out, s.as_bytes());
}

/// Writes at most `u16::MAX` bytes, cut at a character boundary.
pub fn put_short_str(out: &mut Vec<u8>, s: &str) {
    let mut n = s.len().min(u16::MAX as usize);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    put_u16(out, n as u16);
    out.extend_from_slice(&s.as_bytes()[..n]);
}

/// Starts a frame; returns the position to pass to [`end_frame`].
pub fn begin_frame(out: &mut Vec<u8>, ty: u16) -> usize {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    put_u16(out, ty);
    start
}

pub fn end_frame(out: &mut [u8], start: usize) {
    let len = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
}

/// Accumulates bytes from a stream and cuts them into frames. The buffer is
/// reused; it grows only to the largest frame seen.
#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
    start: usize,
    end: usize,
}

impl FrameReader {
    /// Reads once from `r` into free space. Returns what `read` returned.
    pub fn read_from(&mut self, r: &mut impl std::io::Read) -> std::io::Result<usize> {
        if self.start == self.end {
            self.start = 0;
            self.end = 0;
        }
        if self.buf.len() - self.end < 16 * 1024 {
            if self.start > 0 {
                self.buf.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            let want = (self.end + 64 * 1024).max(self.needed());
            if self.buf.len() < want {
                self.buf.resize(want, 0);
            }
        }
        let n = r.read(&mut self.buf[self.end..])?;
        self.end += n;
        Ok(n)
    }

    /// Room for the frame being received. A length beyond `MAX_FRAME` asks for
    /// nothing: `has_frame` rejects it before any memory is spent on it.
    fn needed(&self) -> usize {
        let avail = &self.buf[self.start..self.end];
        if avail.len() < 4 {
            return 0;
        }
        let len = u32::from_le_bytes(avail[..4].try_into().unwrap()) as usize;
        if len > MAX_FRAME {
            return 0;
        }
        (self.end - self.start).max(4 + len)
    }

    /// A complete frame is buffered.
    pub fn has_frame(&self) -> std::result::Result<bool, ProtoError> {
        let avail = &self.buf[self.start..self.end];
        if avail.len() < 4 {
            return Ok(false);
        }
        let len = u32::from_le_bytes(avail[..4].try_into().unwrap()) as usize;
        if !(2..=MAX_FRAME).contains(&len) {
            return Err(ProtoError::TooLarge(len));
        }
        Ok(avail.len() >= 4 + len)
    }

    /// Takes the next complete frame: (type, payload).
    pub fn next_frame(&mut self) -> Result<Option<(u16, &[u8])>> {
        if !self.has_frame()? {
            return Ok(None);
        }
        let avail = &self.buf[self.start..self.end];
        let len = u32::from_le_bytes(avail[..4].try_into().unwrap()) as usize;
        let ty = u16::from_le_bytes(avail[4..6].try_into().unwrap());
        let from = self.start + 6;
        let to = self.start + 4 + len;
        self.start = to;
        Ok(Some((ty, &self.buf[from..to])))
    }

    /// Bytes of buffer held (for stats and budgets).
    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    /// Returns memory after a burst of large frames.
    pub fn shrink(&mut self) {
        self.shrink_to(256 * 1024);
    }

    /// Frees the buffer when it is empty and larger than `limit`.
    pub fn shrink_to(&mut self, limit: usize) {
        if self.start == self.end && self.buf.len() > limit {
            self.buf = Vec::new();
            self.start = 0;
            self.end = 0;
        }
    }
}
