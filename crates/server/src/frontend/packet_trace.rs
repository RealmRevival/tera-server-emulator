// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in packet trace for desktop investigations. `TERA_PACKET_TRACE_PATH` names a TSV file
//! that receives one line per frame: milliseconds since start, connection, direction, canonical
//! opcode name, frame length and the payload in hex. The file holds a full session capture, so
//! keep it under the gitignored `data/` directory.

use parking_lot::Mutex;
use std::{
    fs::File,
    io::{self, LineWriter, Write},
    path::Path,
    sync::OnceLock,
    time::Instant,
};

use tera_protocol::opcode;

struct Trace {
    start: Instant,
    out: Mutex<LineWriter<File>>,
}

static TRACE: OnceLock<Trace> = OnceLock::new();

/// Starts the trace when `var` names a file. Returns the path in use.
pub fn enable_from_env(var: &str) -> io::Result<Option<std::path::PathBuf>> {
    let Some(path) = std::env::var_os(var).map(std::path::PathBuf::from) else {
        return Ok(None);
    };
    let mut file = LineWriter::new(File::create(Path::new(&path))?);
    writeln!(file, "ms\tconnection\tdirection\topcode\tlength\tpayload")?;
    let _ = TRACE.set(Trace {
        start: Instant::now(),
        out: Mutex::new(file),
    });
    Ok(Some(path))
}

/// Records a frame whose opcode field already holds the internal (canonical) opcode.
pub fn record(connection: u32, outgoing: bool, frame: &[u8]) {
    let Some(trace) = TRACE.get() else {
        return;
    };
    let code = frame
        .get(2..4)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let name = opcode::name(code).unwrap_or("?");
    let mut line = format!(
        "{}\t{connection}\t{}\t{name}\t{}\t",
        trace.start.elapsed().as_millis(),
        if outgoing { "S" } else { "C" },
        frame.len()
    );
    for byte in frame.get(4..).unwrap_or_default() {
        line.push_str(&format!("{byte:02x}"));
    }
    line.push('\n');
    let _ = trace.out.lock().write_all(line.as_bytes());
}
