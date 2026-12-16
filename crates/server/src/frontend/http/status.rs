// SPDX-License-Identifier: AGPL-3.0-only
use super::HttpState;
use axum::{Json, extract::State};
use serde::Serialize;
#[derive(Serialize)]
pub(super) struct Status {
    server: String,
    online: usize,
    players: Vec<PlayerStatus>,
}

#[derive(Serialize)]
struct PlayerStatus {
    name: String,
    zone: i32,
    level: i32,
    #[serde(serialize_with = "rounded")]
    x: f32,
    #[serde(serialize_with = "rounded")]
    y: f32,
    #[serde(serialize_with = "rounded")]
    z: f32,
}

fn rounded<S: serde::Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f32((value * 10.0).round_ties_even() / 10.0)
}

pub(super) async fn status(State(state): State<HttpState>) -> Json<Status> {
    let players: Vec<_> = state
        .players
        .lock()
        .players
        .values()
        .map(|player| PlayerStatus {
            name: player.name.clone(),
            zone: player.zone,
            level: player.level,
            x: player.x,
            y: player.y,
            z: player.z,
        })
        .collect();
    Json(Status {
        server: state.server.to_string(),
        online: players.len(),
        players,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, response::IntoResponse};

    #[tokio::test]
    async fn status_json_preserves_public_fields_and_coordinate_rounding() {
        let response = Json(Status {
            server: "LAN".into(),
            online: 1,
            players: vec![PlayerStatus {
                name: "Alice".into(),
                zone: 5,
                level: 2,
                x: 1.25,
                y: -3.75,
                z: 2.06,
            }],
        })
        .into_response();
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], br#"{"server":"LAN","online":1,"players":[{"name":"Alice","zone":5,"level":2,"x":1.2,"y":-3.8,"z":2.1}]}"#);
    }
}
