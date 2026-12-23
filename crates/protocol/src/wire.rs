// SPDX-License-Identifier: AGPL-3.0-only
use crate::{field_u16, invalid};
use std::io;

pub trait Record: Sized {
    fn write(&self, out: &mut Vec<u8>) -> io::Result<()>;
    fn read(bytes: &[u8], pos: &mut usize) -> io::Result<Self>;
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
        Self::read(bytes, &mut 4)
    }
}

pub(crate) fn patch(out: &mut [u8], pos: usize) -> io::Result<()> {
    let count = u16::try_from(out.len()).map_err(|_| invalid())?;
    out[pos..pos + 2].copy_from_slice(&count.to_le_bytes());
    Ok(())
}

pub(crate) fn take<'a>(bytes: &'a [u8], pos: &mut usize, len: usize) -> io::Result<&'a [u8]> {
    let end = pos.checked_add(len).ok_or_else(invalid)?;
    let value = bytes.get(*pos..end).ok_or_else(invalid)?;
    *pos = end;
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

                fn read(bytes: &[u8], pos: &mut usize) -> io::Result<Self> {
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

    fn read(bytes: &[u8], pos: &mut usize) -> io::Result<Self> {
        Ok(u8::read(bytes, pos)? != 0)
    }
}

pub(crate) fn text(bytes: &[u8], offset: u16) -> io::Result<String> {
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

pub(crate) fn read_blob(bytes: &[u8], pos: &mut usize) -> io::Result<Vec<u8>> {
    let mut offset = usize::from(u16::read(bytes, pos)?);
    let count = usize::from(u16::read(bytes, pos)?);
    Ok(take(bytes, &mut offset, count)?.to_vec())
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

pub(crate) fn read_list<T: Record>(bytes: &[u8], pos: &mut usize) -> io::Result<Vec<T>> {
    let count = u16::read(bytes, pos)?;
    let mut next = usize::from(u16::read(bytes, pos)?);
    if usize::from(count) > bytes.len() / 4 {
        return Err(invalid());
    }
    let mut rows = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let start = next;
        if start < 4 || usize::from(u16::read(bytes, &mut next)?) != start {
            return Err(invalid());
        }
        let link = usize::from(u16::read(bytes, &mut next)?);
        if link != 0 && link <= start {
            return Err(invalid());
        }
        rows.push(T::read(bytes, &mut next)?);
        next = link;
    }
    if next != 0 {
        return Err(invalid());
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::C_WHISPER;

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
        assert!(text(&[0, 0, 0x00, 0xd8, 0, 0], 2).is_err());
        assert!(text(&[0, 0, 65, 0], 2).is_err());
        assert!(text(&[0, 0, 65], 2).is_err());
    }
}
