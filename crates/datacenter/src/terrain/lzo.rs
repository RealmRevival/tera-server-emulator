// SPDX-License-Identifier: AGPL-3.0-only
//! LZO1X decompression for the compressed chunks of client map packages.

use std::io;

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "corrupt LZO1X stream")
}

/// Decompresses one LZO1X block into `out`, which it appends to.
pub fn decompress(src: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    let mut ip = 0usize;
    let byte = |ip: &mut usize| -> io::Result<usize> {
        let value = *src.get(*ip).ok_or_else(bad)?;
        *ip += 1;
        Ok(usize::from(value))
    };
    // A run length continued by zero bytes (each worth 255) and a final byte.
    let extended = |ip: &mut usize, base: usize| -> io::Result<usize> {
        let mut length = 0usize;
        while *src.get(*ip).ok_or_else(bad)? == 0 {
            length += 255;
            *ip += 1;
        }
        Ok(length + base + byte(ip)?)
    };
    let literals = |ip: &mut usize, out: &mut Vec<u8>, count: usize| -> io::Result<()> {
        let run = src.get(*ip..*ip + count).ok_or_else(bad)?;
        out.extend_from_slice(run);
        *ip += count;
        Ok(())
    };
    let copy = |out: &mut Vec<u8>, distance: usize, count: usize| -> io::Result<()> {
        let start = out.len().checked_sub(distance).ok_or_else(bad)?;
        for index in 0..count {
            let value = out[start + index];
            out.push(value);
        }
        Ok(())
    };
    let mut state = 0usize;
    if src.first().is_some_and(|&first| first > 17) {
        let count = usize::from(src[0]) - 17;
        ip = 1;
        literals(&mut ip, out, count)?;
        state = if count < 4 { count } else { 4 };
    }
    loop {
        let t = byte(&mut ip)?;
        let next;
        if t < 16 {
            if state == 0 {
                let count = if t == 0 { extended(&mut ip, 15)? } else { t };
                literals(&mut ip, out, count + 3)?;
                state = 4;
                continue;
            }
            next = t & 3;
            let low = byte(&mut ip)?;
            if state == 4 {
                copy(out, 1 + 0x0800 + (t >> 2) + (low << 2), 3)?;
            } else {
                copy(out, 1 + (t >> 2) + (low << 2), 2)?;
            }
        } else {
            let (distance, count);
            if t >= 64 {
                next = t & 3;
                distance = 1 + ((t >> 2) & 7) + (byte(&mut ip)? << 3);
                count = (t >> 5) + 1;
            } else if t >= 32 {
                let mut length = (t & 31) + 2;
                if length == 2 {
                    length = 2 + extended(&mut ip, 31)?;
                }
                let value = byte(&mut ip)? | (byte(&mut ip)? << 8);
                distance = 1 + (value >> 2);
                next = value & 3;
                count = length;
            } else {
                let mut length = (t & 7) + 2;
                if length == 2 {
                    length = 2 + extended(&mut ip, 7)?;
                }
                let value = byte(&mut ip)? | (byte(&mut ip)? << 8);
                let back = ((t & 8) << 11) + (value >> 2);
                if back == 0 {
                    return Ok(());
                }
                distance = back + 0x4000;
                next = value & 3;
                count = length;
            }
            copy(out, distance, count)?;
        }
        state = next;
        literals(&mut ip, out, next)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_runs_and_back_references_decode() {
        // 21 - 17 = 4 literals "abcd"; 0x4c copies 3 bytes from 4 back
        // (1 + ((0x4c >> 2) & 7)); 0x11 0x00 0x00 ends the stream.
        let stream = [21, b'a', b'b', b'c', b'd', 0x4c, 0x00, 0x11, 0x00, 0x00];
        let mut out = Vec::new();
        decompress(&stream, &mut out).unwrap();
        assert_eq!(&out[..4], b"abcd");
        assert_eq!(&out[4..], b"abc");
    }
}
