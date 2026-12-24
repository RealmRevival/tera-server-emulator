// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in packet trace for desktop investigations. `TERA_PACKET_TRACE_PATH` names a TSV file
//! that receives one line per frame: milliseconds since start, connection, direction, canonical
//! opcode name, frame length and the payload in hex. The file holds a full session capture, so
//! keep it under the gitignored `data/` directory. Of a login only the account name is kept; the
//! session ticket and everything else in it is zeroed.

use parking_lot::Mutex;
use std::{
    borrow::Cow,
    fs::File,
    io::{self, LineWriter, Write},
    path::Path,
    sync::OnceLock,
};
use tokio::time::Instant;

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

/// What the trace may hold of a frame, without its header.
fn payload(code: u16, frame: &[u8]) -> Cow<'_, [u8]> {
    let payload = frame.get(4..).unwrap_or_default();
    if code != opcode::C_LOGIN_ARBITER {
        return Cow::Borrowed(payload);
    }
    // Only what is known not to be the ticket stays: the name and where it begins.
    let mut kept = vec![0; payload.len()];
    if let Ok(name) = tera_protocol::account(frame)
        && let Ok(offset) = tera_protocol::field_u16(frame, 4)
    {
        let start = usize::from(offset).saturating_sub(4);
        let name = start..start + name.encode_utf16().count() * 2;
        for range in [0..2, name] {
            if let (Some(kept), Some(payload)) = (kept.get_mut(range.clone()), payload.get(range)) {
                kept.copy_from_slice(payload);
            }
        }
    }
    Cow::Owned(kept)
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
    for byte in payload(code, frame).iter() {
        line.push_str(&format!("{byte:02x}"));
    }
    line.push('\n');
    let _ = trace.out.lock().write_all(line.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ticket_of_a_login_is_not_traced() {
        // Name offset, ticket offset and length, a field, then the name and the ticket.
        let name: Vec<u8> = "dev\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let ticket = b"SECRET-TICKET";
        let mut body = Vec::new();
        for field in [16_u16, 24, ticket.len() as u16, 7, 0, 0] {
            body.extend(field.to_le_bytes());
        }
        body.extend(&name);
        body.extend(ticket);
        let login = tera_protocol::frame(opcode::C_LOGIN_ARBITER, &body).unwrap();
        assert_eq!(tera_protocol::account(&login).unwrap(), "dev");
        let traced = payload(opcode::C_LOGIN_ARBITER, &login);
        assert_eq!(traced.len(), body.len());
        assert_eq!(traced[..2], body[..2]);
        assert_eq!(traced[12..18], name[..6]);
        assert!(traced[2..12].iter().chain(&traced[18..]).all(|&it| it == 0));
        // One that cannot be read is not kept at all.
        let broken = tera_protocol::frame(opcode::C_LOGIN_ARBITER, ticket).unwrap();
        assert!(
            payload(opcode::C_LOGIN_ARBITER, &broken)
                .iter()
                .all(|&it| it == 0)
        );
        let other = tera_protocol::frame(opcode::C_CHAT, ticket).unwrap();
        assert_eq!(*payload(opcode::C_CHAT, &other), *ticket);
    }
}
