// SPDX-License-Identifier: AGPL-3.0-only
mod gm;
mod shop;
mod status;
use crate::{online::Players, persistence::Database};
use axum::{
    Router,
    routing::{get, post},
};
use serde::Serialize;
use std::sync::Arc;
use tera_datacenter::RuntimeCatalog;
#[derive(Clone)]
pub struct HttpState {
    pub server: Arc<str>,
    pub players: Players,
    pub db: Database,
    pub catalog: Arc<RuntimeCatalog>,
}

#[derive(Serialize)]
struct ActionResponse {
    ok: bool,
    message: String,
}

pub fn router(state: HttpState) -> Router {
    Router::new()
        .route("/api/status", get(status::status))
        .route("/shop", get(shop::shop_page))
        .route("/api/shop/catalog", get(shop::shop_catalog))
        .route("/api/shop/buy", post(shop::shop_buy))
        .route("/api/gm/command", post(gm::gm_command))
        .with_state(state)
}
