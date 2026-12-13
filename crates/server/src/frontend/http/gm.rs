// SPDX-License-Identifier: AGPL-3.0-only
//! Launcher GM bridge. Commands run inside the target player's session (see `crate::gm`), so
//! they update the live client; only announcements work without an online target.

use super::{ActionResponse, HttpState};
use crate::{
    online::{GmReply, WorkEvent, find_player},
    social::system_chat,
};
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Deserialize)]
pub(super) struct GmCommandRequest {
    #[serde(default)]
    player: String,
    command: String,
}

fn reply(
    status: StatusCode,
    ok: bool,
    message: impl Into<String>,
) -> (StatusCode, Json<ActionResponse>) {
    (
        status,
        Json(ActionResponse {
            ok,
            message: message.into(),
        }),
    )
}

pub(super) async fn gm_command(
    State(state): State<HttpState>,
    Json(req): Json<GmCommandRequest>,
) -> (StatusCode, Json<ActionResponse>) {
    let text = req.command.trim();
    let Some(word) = text.split_whitespace().next() else {
        return reply(StatusCode::BAD_REQUEST, false, "Empty command.");
    };
    let name = word.strip_prefix('!').unwrap_or(word).to_ascii_lowercase();

    let target = if req.player.trim().is_empty() {
        state.players.lock().players.values().next().cloned()
    } else {
        find_player(&state.players, req.player.trim())
    };
    let Some(target) = target else {
        // An announcement needs no session; with nobody online it simply reaches no one.
        if matches!(name.as_str(), "announce" | "notify" | "msg_system") {
            let message = text[word.len()..].trim();
            if message.is_empty() {
                return reply(
                    StatusCode::BAD_REQUEST,
                    false,
                    format!("Usage: !{name} <message>"),
                );
            }
            if let Ok(frames) = system_chat(&format!("[GM] {message}")) {
                for player in state.players.lock().players.values() {
                    for frame in &frames {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
            return reply(StatusCode::OK, true, format!("Announced: {message}"));
        }
        return reply(StatusCode::NOT_FOUND, false, "No matching online player.");
    };

    let (sender, receiver) = oneshot::channel();
    let event = WorkEvent::Gm {
        line: text.to_owned(),
        reply: sender,
    };
    if target.work_mailbox.send(event).await.is_err() {
        return reply(
            StatusCode::GONE,
            false,
            format!("{} left the world.", target.name),
        );
    }
    match tokio::time::timeout(Duration::from_secs(10), receiver).await {
        Ok(Ok(GmReply { ok, message })) => {
            let message = if message.is_empty() {
                format!("Done on {}.", target.name)
            } else {
                format!("{}: {message}", target.name)
            };
            let status = if ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            };
            reply(status, ok, message)
        }
        Ok(Err(_)) => reply(
            StatusCode::GONE,
            false,
            format!(
                "{} changed zone or left before the command ran.",
                target.name
            ),
        ),
        Err(_) => reply(
            StatusCode::GATEWAY_TIMEOUT,
            false,
            format!(
                "{} did not answer; the character may be loading a zone.",
                target.name
            ),
        ),
    }
}
