// SPDX-License-Identifier: AGPL-3.0-only
use super::{ActionResponse, HttpState};
use crate::{
    npcs::GOLD_ITEM_ID, online::find_player, persistence::with_database, social::system_chat,
};
use axum::{Json, extract::State, http::StatusCode};
use axum::{extract::Query, response::Html};
use serde::Deserialize;
use std::io;
use tera_datacenter::ShopCatalogItem;
#[derive(Deserialize)]
pub(super) struct ShopQuery {
    category: Option<String>,
    q: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ShopBuyRequest {
    player: String,
    item_id: u32,
    #[serde(default = "default_one")]
    amount: u32,
}

fn default_one() -> u32 {
    1
}

pub(super) async fn shop_page() -> Html<&'static str> {
    Html(SHOP_HTML)
}

pub(super) async fn shop_catalog(
    State(state): State<HttpState>,
    Query(query): Query<ShopQuery>,
) -> Json<Vec<ShopCatalogItem>> {
    let cat = query
        .category
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let needle = query.q.as_deref().unwrap_or("").trim().to_lowercase();
    let items = state
        .catalog
        .shop_items()
        .iter()
        .filter(|item| {
            (cat.is_empty() || item.shop_category.to_lowercase() == cat)
                && (needle.is_empty()
                    || item.name.to_lowercase().contains(&needle)
                    || item.template_id.to_string().contains(&needle))
        })
        .cloned()
        .collect();
    Json(items)
}

pub(super) async fn shop_buy(
    State(state): State<HttpState>,
    Json(req): Json<ShopBuyRequest>,
) -> (StatusCode, Json<ActionResponse>) {
    if req.item_id == 0 || req.amount == 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(ActionResponse {
                ok: false,
                message: "Invalid item or amount.".into(),
            }),
        );
    }
    let Some(target) = find_player(&state.players, &req.player) else {
        return (
            StatusCode::NOT_FOUND,
            Json(ActionResponse {
                ok: false,
                message: format!("Online character '{}' not found.", req.player),
            }),
        );
    };
    let granted = with_database(state.db.clone(), move |db| {
        db.grant_loot(target.id, req.item_id, req.amount, GOLD_ITEM_ID)
            .map_err(io::Error::other)
    })
    .await;
    match granted {
        Ok(Some(_)) => {
            if let Ok(frames) = system_chat(&format!(
                "[TERA Shop] Delivered item #{} x{} to {}.",
                req.item_id, req.amount, target.name
            )) {
                for frame in frames {
                    let _ = target.mailbox.try_send(frame);
                }
            }
            (
                StatusCode::OK,
                Json(ActionResponse {
                    ok: true,
                    message: format!("Delivered item #{} x{}.", req.item_id, req.amount),
                }),
            )
        }
        Ok(None) => (
            StatusCode::CONFLICT,
            Json(ActionResponse {
                ok: false,
                message: "Inventory full or item rejected.".into(),
            }),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ActionResponse {
                ok: false,
                message: error.to_string(),
            }),
        ),
    }
}

const SHOP_HTML: &str = r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>TERA Local Shop</title>
<style>
body{background:#101c26;color:#e8eef2;font-family:Arial,sans-serif;margin:16px}
h1{color:#8be0c8;margin:0 0 12px}
input,button{padding:6px 10px;border-radius:4px;border:1px solid #2b4758;background:#1a2d3a;color:#e8eef2}
button{cursor:pointer;background:#266d5e;border-color:#3a9a84}
table{width:100%;border-collapse:collapse;margin-top:12px}
th,td{border-bottom:1px solid #243b49;padding:6px 8px;text-align:left;font-size:13px}
</style></head>
<body>
<h1>TERA Local Shop</h1>
<div><input id="q" placeholder="Search items..." onkeyup="load()"> <span id="msg"></span></div>
<table><thead><tr><th>ID</th><th>Name</th><th>Category</th><th>Action</th></tr></thead><tbody id="rows"></tbody></table>
<script>
function getParam(k){var m=location.search.match(new RegExp('[?&]'+k+'=([^&]+)'));return m?decodeURIComponent(m[1]):'';}
var player=getParam('player');
function buy(id,amt){
  var x=new XMLHttpRequest();x.open('POST','/api/shop/buy',true);x.setRequestHeader('Content-Type','application/json');
  x.onreadystatechange=function(){if(x.readyState===4){var r=JSON.parse(x.responseText);document.getElementById('msg').innerText=r.message;}};
  x.send(JSON.stringify({player:player,itemId:id,amount:amt||1}));
}
function load(){
  var q=document.getElementById('q').value||'';
  var x=new XMLHttpRequest();x.open('GET','/api/shop/catalog?q='+encodeURIComponent(q),true);
  x.onreadystatechange=function(){if(x.readyState===4&&x.status===200){
    var items=JSON.parse(x.responseText).slice(0,100),h='';
    for(var i=0;i<items.length;i++){var it=items[i];
      h+='<tr><td>'+it.TemplateId+'</td><td>'+it.Name+'</td><td>'+it.ShopCategory+'</td><td><button onclick="buy('+it.TemplateId+','+(it.Amount||1)+')">Claim</button></td></tr>';
    }
    document.getElementById('rows').innerHTML=h;
  }};
  x.send();
}
load();
</script>
</body></html>"#;
