// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
};

struct Field<'a> {
    name: &'a str,
    ty: &'a str,
    default: Option<&'a str>,
}

fn parameter(ty: &str) -> &str {
    ty.split_once('<').unwrap().1.strip_suffix('>').unwrap()
}

fn emit(out: &mut String, kind: &str, name: &str, fields: &[Field]) {
    writeln!(
        out,
        "#[derive(Debug, Clone, PartialEq)]\npub struct {name} {{"
    )
    .unwrap();
    let mut min_size = 4usize;
    let mut defaults = String::new();
    let mut fixed = String::new();
    let mut tail = String::new();
    let mut read = String::new();
    let mut init = String::new();
    for Field {
        name: f,
        ty,
        default,
    } in fields
    {
        min_size += match *ty {
            "string" | "int16" | "uint16" => 2,
            "bytes" | "blob" | "float" | "int32" | "uint32" => 4,
            "int64" | "uint64" | "double" | "stamp" => 8,
            "byte" | "bool" => 1,
            t if t.starts_with("array<") => 4,
            t if t.starts_with("pad<") || t.starts_with("fixedbytes<") => {
                parameter(t).parse::<usize>().unwrap()
            }
            _ => 0,
        };
        let mut dtype = String::new();
        let mut initial = default.unwrap_or("Default::default()").to_owned();
        // A stamp is the client's send counter and checksum. The server has no use for either.
        if *ty == "stamp" || ty.starts_with("pad<") {
            let n = if *ty == "stamp" { "8" } else { parameter(ty) };
            writeln!(fixed, "        out.extend([0u8; {n}]);").unwrap();
            writeln!(read, "        take(bytes, pos, {n})?;").unwrap();
            continue;
        }
        let expression = match *ty {
            "string" => {
                dtype.push_str("String");
                if let Some(value) = default {
                    initial = format!("{value}.to_owned()");
                }
                writeln!(fixed, "        let off_{f} = reserve(out);").unwrap();
                writeln!(tail, "        write_text(out, off_{f}, &self.{f})?;").unwrap();
                "text(bytes, u16::read(bytes, pos)?)?".into()
            }
            "bytes" | "blob" => {
                dtype.push_str("Vec<u8>");
                writeln!(fixed, "        let off_{f} = reserve(out);\n        write_count(out, self.{f}.len())?;").unwrap();
                let keep_empty_offset = *ty == "blob";
                writeln!(
                    tail,
                    "        write_blob(out, off_{f}, &self.{f}, {keep_empty_offset})?;"
                )
                .unwrap();
                "read_blob(bytes, pos)?".into()
            }
            t if t.starts_with("array<") => {
                dtype = format!("Vec<{}>", parameter(t));
                writeln!(fixed, "        write_count(out, self.{f}.len())?;\n        let off_{f} = reserve(out);").unwrap();
                writeln!(tail, "        write_list(out, off_{f}, &self.{f})?;").unwrap();
                "read_list(bytes, pos)?".into()
            }
            t if t.starts_with("fixedbytes<") => {
                let n = parameter(t);
                dtype = format!("[u8; {n}]");
                initial = format!("[0; {n}]");
                writeln!(fixed, "        out.extend(self.{f});").unwrap();
                format!("take(bytes, pos, {n})?.try_into().unwrap()")
            }
            t => {
                dtype.push_str(match t {
                    "float" => "f32",
                    "double" => "f64",
                    "byte" => "u8",
                    "int16" => "i16",
                    "uint16" => "u16",
                    "int32" => "i32",
                    "uint32" => "u32",
                    "int64" => "i64",
                    "uint64" => "u64",
                    other => other,
                });
                if t == "float" && default.is_some() {
                    initial = format!("{}f32", initial.trim_end_matches('f'));
                }
                writeln!(fixed, "        self.{f}.write(out)?;").unwrap();
                format!("{dtype}::read(bytes, pos)?")
            }
        };
        writeln!(out, "    pub {f}: {dtype},").unwrap();
        writeln!(defaults, "            {f}: {initial},").unwrap();
        writeln!(read, "        let {f} = {expression};").unwrap();
        writeln!(init, "            {f},").unwrap();
    }
    writeln!(
        out,
        "}}\n\nimpl Default for {name} {{\n    fn default() -> Self {{\n        Self {{\n{defaults}        }}\n    }}\n}}\n"
    )
    .unwrap();
    writeln!(out, "impl Record for {name} {{\n    fn write(&self, out: &mut Vec<u8>) -> io::Result<()> {{\n{fixed}{tail}        Ok(())\n    }}").unwrap();
    writeln!(out, "\n    fn read(bytes: &[u8], pos: &mut usize) -> io::Result<Self> {{\n{read}        Ok(Self {{\n{init}        }})\n    }}\n}}\n").unwrap();
    if kind == "packet" {
        writeln!(
            out,
            "impl Packet for {name} {{\n    const OPCODE: u16 = opcode::{name};\n    const MIN_SIZE: usize = {min_size};\n}}\n"
        )
        .unwrap();
    }
}

pub fn generate(directory: &Path, target: &Path) {
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut paths = fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    let mut definitions = BTreeMap::new();
    let mut out = String::new();
    let mut cases = String::new();
    for path in paths
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "prot"))
    {
        println!("cargo:rerun-if-changed={}", path.display());
        let source = fs::read_to_string(&path).unwrap();
        let mut lines = source
            .lines()
            .map(|s| s.split('#').next().unwrap().trim())
            .filter(|s| !s.is_empty());
        while let Some(header) = lines.next() {
            let (kind, name) = header.strip_suffix(" {").unwrap().split_once(' ').unwrap();
            assert!(
                matches!(kind, "packet" | "struct"),
                "{}: invalid definition kind {kind}",
                path.display()
            );
            if let Some(previous) = definitions.insert(name.to_owned(), path.clone()) {
                panic!(
                    "duplicate definition {name}: {} and {}",
                    previous.display(),
                    path.display()
                );
            }
            let mut fields = Vec::new();
            let mut names = BTreeSet::new();
            loop {
                let line = lines.next().expect("unclosed schema definition");
                if line == "}" {
                    break;
                }
                let field = line.strip_suffix(';').unwrap();
                let (ty, rest) = field.split_once(' ').unwrap();
                let (name, default) = rest
                    .split_once(" = ")
                    .map_or((rest, None), |(n, d)| (n, Some(d)));
                assert!(
                    names.insert(name),
                    "{}: duplicate field {name}",
                    path.display()
                );
                fields.push(Field { name, ty, default });
            }
            emit(&mut out, kind, name, &fields);
            if kind == "packet" {
                writeln!(
                    cases,
                    "        opcode::{name} => check::<{name}>(bytes, default),"
                )
                .unwrap();
            }
        }
    }
    writeln!(out, "#[cfg(test)]\nfn check_fixture(bytes: &[u8], default: bool) {{\n    match crate::field_u16(bytes, 2).unwrap() {{\n{cases}        _ => panic!(\"unknown fixture\"),\n    }}\n}}").unwrap();
    fs::write(target.join("packets.rs"), out).unwrap();
}
