// SPDX-License-Identifier: AGPL-3.0-only
use crate::{field_u16, invalid};
use std::io;

pub trait Record: Sized {
    fn write(&self, out: &mut Vec<u8>) -> io::Result<()>;
    fn read(bytes: &[u8], pos: &mut Cursor) -> io::Result<Self>;
}

/// A packet may name the same text, bytes or rows in many places. All that is read may be at most
/// this many times the packet, so that a small packet cannot fill the memory. The client writes
/// everything once.
const MOST_READ: usize = 4;

/// Where a packet is read, and how much of it may still be read.
pub struct Cursor {
    at: usize,
    left: usize,
}

impl Cursor {
    /// Reads `bytes` from the place `at` on.
    pub fn at(bytes: &[u8], at: usize) -> Self {
        Self {
            at,
            left: bytes.len().saturating_mul(MOST_READ),
        }
    }

    fn spend(&mut self, bytes: usize) -> io::Result<()> {
        self.left = self.left.checked_sub(bytes).ok_or_else(invalid)?;
        Ok(())
    }
}

pub trait Packet: Record {
    const OPCODE: u16;
    const MIN_SIZE: usize = 4;

    fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(Self::MIN_SIZE.max(128));
        self.encode_into(&mut out)?;
        Ok(out)
    }

    fn encode_into(&self, out: &mut Vec<u8>) -> io::Result<()> {
        out.clear();
        out.reserve(Self::MIN_SIZE);
        out.extend([0, 0]);
        out.extend(Self::OPCODE.to_le_bytes());
        self.write(out)?;
        patch(out, 0)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        if usize::from(field_u16(bytes, 0)?) != bytes.len() || field_u16(bytes, 2)? != Self::OPCODE
        {
            return Err(invalid());
        }
        Self::read(bytes, &mut Cursor::at(bytes, 4))
    }
}

pub(crate) fn patch(out: &mut [u8], pos: usize) -> io::Result<()> {
    let count = u16::try_from(out.len()).map_err(|_| invalid())?;
    out[pos..pos + 2].copy_from_slice(&count.to_le_bytes());
    Ok(())
}

pub(crate) fn take<'a>(bytes: &'a [u8], pos: &mut Cursor, len: usize) -> io::Result<&'a [u8]> {
    let end = pos.at.checked_add(len).ok_or_else(invalid)?;
    let value = bytes.get(pos.at..end).ok_or_else(invalid)?;
    pos.spend(len)?;
    pos.at = end;
    Ok(value)
}

macro_rules! numbers {
    ($($number:ty),* $(,)?) => {
        $(
            impl Record for $number {
                fn write(&self, out: &mut Vec<u8>) -> io::Result<()> {
                    out.extend(self.to_le_bytes());
                    Ok(())
                }

                fn read(bytes: &[u8], pos: &mut Cursor) -> io::Result<Self> {
                    let value = take(bytes, pos, size_of::<Self>())?;
                    Ok(Self::from_le_bytes(value.try_into().unwrap()))
                }
            }
        )*
    };
}

numbers!(u8, i16, u16, i32, u32, i64, u64, f32, f64);

impl Record for bool {
    fn write(&self, out: &mut Vec<u8>) -> io::Result<()> {
        u8::from(*self).write(out)
    }

    fn read(bytes: &[u8], pos: &mut Cursor) -> io::Result<Self> {
        Ok(u8::read(bytes, pos)? != 0)
    }
}

pub(crate) fn text(bytes: &[u8], pos: &mut Cursor) -> io::Result<String> {
    let offset = u16::read(bytes, pos)?;
    if offset == 0 {
        return Ok(String::new());
    }
    let bytes = bytes.get(usize::from(offset)..).ok_or_else(invalid)?;
    let mut words = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b));
    let mut terminated = false;
    let units = words.by_ref().take_while(|&word| {
        if word == 0 {
            terminated = true;
            false
        } else {
            true
        }
    });
    let mut result = String::new();
    for decoded in char::decode_utf16(units) {
        result.push(decoded.map_err(|_| invalid())?);
    }
    if !terminated {
        return Err(invalid());
    }
    // UTF-8 is never shorter than half of UTF-16.
    pos.spend(result.len())?;
    Ok(result)
}

pub(crate) fn reserve(out: &mut Vec<u8>) -> usize {
    let offset = out.len();
    out.extend([0, 0]);
    offset
}

pub(crate) fn write_count(out: &mut Vec<u8>, count: usize) -> io::Result<()> {
    u16::try_from(count).map_err(|_| invalid())?.write(out)
}

pub(crate) fn write_text(out: &mut Vec<u8>, offset: usize, value: &str) -> io::Result<()> {
    patch(out, offset)?;
    out.reserve(value.len().saturating_mul(2).saturating_add(2));
    if value.is_ascii() {
        for byte in value.bytes() {
            out.extend([byte, 0]);
        }
    } else {
        for word in value.encode_utf16() {
            out.extend(word.to_le_bytes());
        }
    }
    out.extend([0, 0]);
    Ok(())
}

pub(crate) fn read_blob(bytes: &[u8], pos: &mut Cursor) -> io::Result<Vec<u8>> {
    let offset = usize::from(u16::read(bytes, pos)?);
    let count = usize::from(u16::read(bytes, pos)?);
    let after = std::mem::replace(&mut pos.at, offset);
    let value = take(bytes, pos, count)?.to_vec();
    pos.at = after;
    Ok(value)
}

pub(crate) fn write_blob(
    out: &mut Vec<u8>,
    offset: usize,
    value: &[u8],
    keep_empty_offset: bool,
) -> io::Result<()> {
    if keep_empty_offset || !value.is_empty() {
        patch(out, offset)?;
        out.extend(value);
    }
    Ok(())
}

pub(crate) fn write_list<T: Record>(
    out: &mut Vec<u8>,
    mut link: usize,
    rows: &[T],
) -> io::Result<()> {
    for row in rows {
        patch(out, link)?;
        let here = u16::try_from(out.len()).map_err(|_| invalid())?;
        here.write(out)?;
        link = out.len();
        0u16.write(out)?;
        row.write(out)?;
    }
    Ok(())
}

pub(crate) fn read_list<T: Record>(bytes: &[u8], pos: &mut Cursor) -> io::Result<Vec<T>> {
    let count = usize::from(u16::read(bytes, pos)?);
    let mut next = usize::from(u16::read(bytes, pos)?);
    // Each row has at least its two places.
    if count > bytes.len() / 4 || count > pos.left / 4 {
        return Err(invalid());
    }
    let after = pos.at;
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let start = next;
        pos.at = start;
        if start < 4 || usize::from(u16::read(bytes, pos)?) != start {
            return Err(invalid());
        }
        let link = usize::from(u16::read(bytes, pos)?);
        if link != 0 && link <= start {
            return Err(invalid());
        }
        rows.push(T::read(bytes, pos)?);
        next = link;
    }
    if next != 0 {
        return Err(invalid());
    }
    pos.at = after;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::{C_SAVE_CLIENT_UI_SETTING, C_WHISPER};

    #[test]
    fn reusable_encoding_preserves_unicode_and_truncates_previous_frame() {
        let mut buffer = vec![0xff; 4096];
        for value in ["ASCII", "Română 日本語 🦀", "", "a"] {
            let packet = C_WHISPER {
                Target: value.into(),
                Message: value.into(),
            };
            packet.encode_into(&mut buffer).unwrap();
            assert_eq!(buffer, packet.encode().unwrap());
            assert_eq!(C_WHISPER::decode(&buffer).unwrap(), packet);
        }
    }

    #[test]
    fn malformed_utf16_is_rejected() {
        let read = |bytes: &[u8]| {
            let mut pos = Cursor {
                at: 0,
                left: usize::MAX,
            };
            text(bytes, &mut pos)
        };
        assert_eq!(read(&[2, 0, 65, 0, 0, 0]).unwrap(), "A");
        assert!(read(&[2, 0, 0x00, 0xd8, 0, 0]).is_err());
        assert!(read(&[2, 0, 65, 0]).is_err());
        assert!(read(&[2, 0, 65]).is_err());
    }

    /// A list whose rows all name the same text.
    #[test]
    fn a_packet_cannot_name_one_text_without_end() {
        let packet = |rows: usize, letters: usize| {
            let size = 16 + rows * 15 + letters * 2 + 2;
            let mut bytes = vec![0; size];
            let mut put = |at: usize, value: usize| {
                bytes[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
            };
            put(0, size);
            put(2, C_SAVE_CLIENT_UI_SETTING::OPCODE.into());
            put(4, rows);
            put(6, 16);
            for row in 0..rows {
                let start = 16 + row * 15;
                put(start, start);
                put(start + 2, if row + 1 < rows { start + 15 } else { 0 });
                put(start + 4, 16 + rows * 15);
            }
            for letter in 0..letters {
                put(16 + rows * 15 + letter * 2, usize::from(b'a'));
            }
            bytes
        };
        let few = C_SAVE_CLIENT_UI_SETTING::decode(&packet(3, 10)).unwrap();
        assert!(few.Windows.iter().all(|window| window.Name == "aaaaaaaaaa"));
        assert!(C_SAVE_CLIENT_UI_SETTING::decode(&packet(2_194, 16_300)).is_err());
        assert!(C_SAVE_CLIENT_UI_SETTING::decode(&packet(100, 16_300)).is_err());
    }
}
