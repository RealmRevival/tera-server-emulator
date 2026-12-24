// SPDX-License-Identifier: AGPL-3.0-only
use std::io;
use tera_crypto::Session;
use tera_protocol::{
    OpcodeMap, field_u16, invalid, opcode,
    packets::{S_LOAD_TOPO, S_START_ACTION_SCRIPT},
    wire::Packet,
};
use tokio::time::Instant;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};
/// Seed of the server key check tail.
const KEY_SEED: u64 = 0x8061_de42_b4a4_9c43;

/// Eight-byte check tail over `head`.
fn check_tail(seed: u64, head: &[u8]) -> [u8; 8] {
    let mut h = seed;
    for &b in head {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h.to_le_bytes()
}

/// A random server key whose last eight bytes check the rest.
fn server_key(key: &mut [u8; 128]) -> io::Result<()> {
    getrandom::fill(&mut key[..120]).map_err(|e| io::Error::other(e.to_string()))?;
    let tail = check_tail(KEY_SEED, &key[..120]);
    key[120..].copy_from_slice(&tail);
    Ok(())
}

pub(super) async fn accept_keys(stream: &mut TcpStream) -> io::Result<Session> {
    stream.write_all(&1u32.to_le_bytes()).await?;
    let mut clients = [[0u8; 128]; 2];
    let mut servers = [[0u8; 128]; 2];
    for (client, server) in clients.iter_mut().zip(&mut servers) {
        stream.read_exact(client).await?;
        server_key(server)?;
        stream.write_all(server).await?;
    }
    Ok(Session::server(
        &clients[0],
        &clients[1],
        &servers[0],
        &servers[1],
    ))
}

pub(super) async fn read_frame_into(
    stream: &mut (impl AsyncRead + Unpin),
    cipher: &mut tera_crypto::Pike,
    bytes: &mut Vec<u8>,
) -> io::Result<()> {
    let mut header = [0; 4];
    stream.read_exact(&mut header).await?;
    cipher.apply(&mut header);
    let length = usize::from(field_u16(&header, 0)?);
    if length < 4 {
        return Err(invalid());
    }
    bytes.resize(length, 0);
    bytes[..4].copy_from_slice(&header);
    stream.read_exact(&mut bytes[4..]).await?;
    cipher.apply(&mut bytes[4..]);
    Ok(())
}

pub(super) async fn send_frame(
    stream: &mut (impl AsyncWrite + Unpin),
    cipher: &mut tera_crypto::Pike,
    opcodes: &OpcodeMap,
    connection: u32,
    mut frame: Vec<u8>,
) -> io::Result<()> {
    crate::packet_trace::record(connection, true, &frame);
    let code = opcodes
        .outgoing(field_u16(&frame, 2)?)
        .ok_or_else(invalid)?;
    frame[2..4].copy_from_slice(&code.to_le_bytes());
    cipher.apply(&mut frame);
    stream.write_all(&frame).await
}

pub(super) async fn send_work_frames(
    stream: &mut (impl AsyncWrite + Unpin),
    cipher: &mut tera_crypto::Pike,
    opcodes: &OpcodeMap,
    connection: u32,
    frames: Vec<Vec<u8>>,
    trace_travel: bool,
    player: u64,
) -> io::Result<()> {
    let mut departure = None;
    for frame in frames {
        let code = trace_travel.then(|| field_u16(&frame, 2)).transpose()?;
        let script = match code {
            Some(opcode::S_START_ACTION_SCRIPT) => S_START_ACTION_SCRIPT::decode(&frame)
                .ok()
                .filter(|script| script.GameId == player),
            _ => None,
        };
        let topology = match code {
            Some(opcode::S_LOAD_TOPO) if departure.is_some() => S_LOAD_TOPO::decode(&frame).ok(),
            _ => None,
        };
        send_frame(stream, cipher, opcodes, connection, frame).await?;
        if let Some(script) = script {
            departure = Some((script.ScriptId, Instant::now()));
        }
        if let Some(topology) = topology
            && let Some((script_id, sent_at)) = departure.take()
        {
            tracing::info!(
                target: "work_travel",
                "script_id={script_id} zone_id={} script_to_topology_us={}",
                topology.Zone,
                sent_at.elapsed().as_micros()
            );
        }
    }
    Ok(())
}
