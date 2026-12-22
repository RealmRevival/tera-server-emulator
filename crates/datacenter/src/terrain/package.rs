// SPDX-License-Identifier: AGPL-3.0-only
//! Just enough of the client's Unreal Engine 3 package format (file version 897) to read the
//! terrain of a map tile: the summary, LZO-compressed chunks, the name, import and export
//! tables, and tagged properties.

use std::io;

const TAG: u32 = 0x9E2A_83C1;
const COMPRESS_LZO: u32 = 2;
/// Largest decompressed package accepted (map packages stay well below it).
const MAX_PACKAGE: usize = 1 << 30;

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("map package: {what}"))
}

pub(super) struct Reader<'a> {
    pub(super) data: &'a [u8],
    pub(super) pos: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let bytes = self
            .data
            .get(self.pos..self.pos + count)
            .ok_or_else(|| bad("truncated"))?;
        self.pos += count;
        Ok(bytes)
    }

    pub(super) fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    pub(super) fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub(super) fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    pub(super) fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn string(&mut self) -> io::Result<String> {
        let length = self.i32()?;
        Ok(match length {
            0 => String::new(),
            length if length > 0 => {
                let bytes = self.take(length as usize)?;
                bytes[..bytes.len() - 1]
                    .iter()
                    .map(|&b| char::from(b))
                    .collect()
            }
            length => {
                let units: Vec<u16> = self
                    .take(length.unsigned_abs() as usize * 2)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&pair| u16::from_le_bytes(pair))
                    .collect();
                String::from_utf16_lossy(&units[..units.len() - 1])
            }
        })
    }
}

pub(super) struct Export {
    pub(super) class: String,
    pub(super) name: String,
    pub(super) offset: usize,
    pub(super) size: usize,
}

pub(super) struct Package {
    pub(super) data: Vec<u8>,
    pub(super) names: Vec<String>,
    pub(super) exports: Vec<Export>,
}

/// One tagged property: its name, type and raw value bytes.
pub(super) struct Property<'a> {
    pub(super) name: &'a str,
    pub(super) kind: &'a str,
    pub(super) value: &'a [u8],
}

impl Package {
    pub(super) fn parse(file: &[u8]) -> io::Result<Self> {
        let mut r = Reader::new(file, 0);
        if r.u32()? != TAG {
            return Err(bad("not an Unreal package"));
        }
        let _version = r.u16()?;
        let _licensee = r.u16()?;
        let _header_size = r.u32()?;
        let _folder = r.string()?;
        let _flags = r.u32()?;
        let name_count = r.u32()? as usize;
        let name_offset = r.u32()? as usize;
        let export_count = r.u32()? as usize;
        let export_offset = r.u32()? as usize;
        let import_count = r.u32()? as usize;
        let import_offset = r.u32()? as usize;
        // Depends, import/export GUIDs, thumbnails and the package GUID.
        r.pos += 4 * 5 + 16;
        let generations = r.u32()? as usize;
        if generations > 1_000 {
            return Err(bad("generation count"));
        }
        r.pos += 12 * generations;
        let _engine = r.u32()?;
        let _cooker = r.u32()?;
        let compression = r.u32()?;
        let chunk_count = r.u32()? as usize;
        if chunk_count > 100_000 {
            return Err(bad("chunk count"));
        }
        let mut chunks = Vec::with_capacity(chunk_count);
        for _ in 0..chunk_count {
            chunks.push((
                r.u32()? as usize,
                r.u32()? as usize,
                r.u32()? as usize,
                r.u32()? as usize,
            ));
        }
        let data = if chunk_count == 0 {
            file.to_vec()
        } else {
            if compression != COMPRESS_LZO {
                return Err(bad("unsupported compression"));
            }
            inflate(file, &chunks)?
        };
        // Each table entry takes at least 8 bytes, so a count beyond that is corrupt.
        if [name_count, import_count, export_count]
            .iter()
            .any(|&count| count > data.len() / 8)
        {
            return Err(bad("table size"));
        }
        let mut names = Vec::with_capacity(name_count);
        let mut r = Reader::new(&data, name_offset);
        for _ in 0..name_count {
            names.push(r.string()?);
            r.u64()?;
        }
        let name = |index: i32, number: i32| -> io::Result<String> {
            let base = names
                .get(usize::try_from(index).map_err(|_| bad("name index"))?)
                .ok_or_else(|| bad("name index"))?;
            Ok(if number > 0 {
                format!("{base}_{}", number - 1)
            } else {
                base.clone()
            })
        };
        let mut imports = Vec::with_capacity(import_count);
        let mut r = Reader::new(&data, import_offset);
        for _ in 0..import_count {
            r.pos += 16; // class package and class names
            let _outer = r.i32()?;
            let (object, number) = (r.i32()?, r.i32()?);
            imports.push(name(object, number)?);
        }
        let mut raw = Vec::with_capacity(export_count);
        let mut r = Reader::new(&data, export_offset);
        for _ in 0..export_count {
            let class = r.i32()?;
            let _super = r.i32()?;
            let _outer = r.i32()?;
            let (object, number) = (r.i32()?, r.i32()?);
            let _archetype = r.i32()?;
            let _flags = r.u64()?;
            let size = r.i32()?;
            let offset = r.i32()?;
            let _export_flags = r.u32()?;
            let net_objects = r.u32()? as usize;
            r.pos += 4 * net_objects + 16 + 4;
            raw.push((class, name(object, number)?, size, offset));
        }
        let exports = raw
            .iter()
            .map(|(class, name, size, offset)| Export {
                name: name.clone(),
                class: match *class {
                    0 => "Class".into(),
                    index if index < 0 => imports
                        .get(index.unsigned_abs() as usize - 1)
                        .cloned()
                        .unwrap_or_default(),
                    index => raw
                        .get(index as usize - 1)
                        .map(|export| export.1.clone())
                        .unwrap_or_default(),
                },
                offset: (*offset).max(0) as usize,
                size: (*size).max(0) as usize,
            })
            .collect();
        Ok(Self {
            data,
            names,
            exports,
        })
    }

    /// A name value with its instance number (`Island` 8 reads `Island_7`).
    fn full_name(&self, value: &[u8]) -> Option<String> {
        let word = |at: usize| {
            value
                .get(at..at + 4)
                .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
        };
        let name = self.names.get(word(0)? as usize)?;
        Some(match word(4)? {
            0 => name.clone(),
            number => format!("{name}_{}", number - 1),
        })
    }

    fn name_at(&self, r: &mut Reader<'_>) -> io::Result<Option<&str>> {
        let index = r.i32()?;
        let _number = r.i32()?;
        Ok(usize::try_from(index)
            .ok()
            .and_then(|index| self.names.get(index))
            .map(String::as_str))
    }

    /// The tagged properties of `export` and the offset where its native data begins.
    /// Actors carry a state frame before their net index; the properties start after it.
    pub(super) fn properties(&self, export: &Export) -> io::Result<(Vec<Property<'_>>, usize)> {
        let end = export.offset + export.size;
        // Objects start with their net index (4 bytes), components with their template owner
        // and net index (8), actors with a state frame first (0x1a).
        for prefix in [4, 8, 0x1a] {
            if let Ok(found) = self.read_properties(export.offset + prefix, end) {
                return Ok(found);
            }
        }
        Err(bad("unreadable properties"))
    }

    pub(super) fn read_properties(
        &self,
        start: usize,
        end: usize,
    ) -> io::Result<(Vec<Property<'_>>, usize)> {
        let mut r = Reader::new(&self.data[..end.min(self.data.len())], start);
        let mut out = Vec::new();
        loop {
            let name = self.name_at(&mut r)?.ok_or_else(|| bad("property name"))?;
            if name == "None" {
                return Ok((out, r.pos));
            }
            let kind = self.name_at(&mut r)?.ok_or_else(|| bad("property type"))?;
            if !kind.ends_with("Property") {
                return Err(bad("property type"));
            }
            let size = usize::try_from(r.i32()?).map_err(|_| bad("property size"))?;
            let _index = r.i32()?;
            if matches!(kind, "StructProperty" | "ByteProperty") {
                self.name_at(&mut r)?;
            }
            let size = if kind == "BoolProperty" { 1 } else { size };
            let value = r.take(size)?;
            out.push(Property { name, kind, value });
        }
    }
}

/// The levels a persistent package streams in: streaming class and package name.
pub(super) fn streamed_levels(file: &[u8]) -> io::Result<Vec<(String, String)>> {
    let package = Package::parse(file)?;
    let mut out = Vec::new();
    for export in &package.exports {
        if !export.class.contains("LevelStreaming") || export.class.ends_with("Volume") {
            continue;
        }
        let Ok((properties, _)) = package.properties(export) else {
            continue;
        };
        if let Some(name) = properties
            .iter()
            .find(|property| property.name == "PackageName")
            .and_then(|property| package.full_name(property.value))
        {
            out.push((export.class.clone(), name));
        }
    }
    Ok(out)
}

fn inflate(file: &[u8], chunks: &[(usize, usize, usize, usize)]) -> io::Result<Vec<u8>> {
    let first = chunks.iter().map(|chunk| chunk.0).min().unwrap_or(0);
    let total = chunks
        .iter()
        .map(|&(offset, size, _, _)| offset + size)
        .max()
        .unwrap_or(0);
    if total > MAX_PACKAGE || first > file.len() {
        return Err(bad("chunk table"));
    }
    let mut data = vec![0u8; total];
    data[..first].copy_from_slice(file.get(..first).ok_or_else(|| bad("truncated"))?);
    for &(offset, _, compressed_offset, _) in chunks {
        let mut r = Reader::new(file, compressed_offset);
        if r.u32()? != TAG {
            return Err(bad("chunk tag"));
        }
        let _block_size = r.u32()?;
        let _compressed = r.u32()?;
        let uncompressed = r.u32()? as usize;
        if uncompressed > MAX_PACKAGE {
            return Err(bad("chunk size"));
        }
        let mut blocks = Vec::new();
        let mut covered = 0;
        while covered < uncompressed {
            let (packed, unpacked) = (r.u32()? as usize, r.u32()? as usize);
            blocks.push((packed, unpacked));
            covered += unpacked;
        }
        let mut source = r.pos;
        let mut target = offset;
        let mut block = Vec::new();
        for (packed, unpacked) in blocks {
            block.clear();
            super::lzo::decompress(
                file.get(source..source + packed)
                    .ok_or_else(|| bad("truncated"))?,
                &mut block,
            )?;
            let end = (target + block.len()).min(data.len());
            data[target..end].copy_from_slice(&block[..end - target]);
            source += packed;
            target += unpacked;
        }
    }
    Ok(data)
}
