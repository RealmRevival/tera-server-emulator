// SPDX-License-Identifier: AGPL-3.0-only
//! Native TERA Store (`ContractInGameShop`, contract type 63) backed by the
//! DataCenter `shop_items.json` catalog (`RuntimeCatalog::shop_items`) with
//! native client icons, localized names, tooltips, and 3D character preview.
//!
//! For `__BHS__TCAT__` categories the client resolves each product's icon,
//! name, tooltip, rarity border, and 3D preview model by parsing the decimal
//! item template ID from `S_INGAMESHOP_PRODUCT_DATA.Name` (and `Description`),
//! alongside `S_INGAMESHOP_PRODUCT_ITEMID`.

use std::{
    collections::HashSet,
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    combat::loot_item_popup,
    handlers::dressing_room,
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

pub const CONTRACT_TYPE: i32 = 63;
const ROOT_CATEGORY_ID: &str = "__BHS__TCAT__";
static NEXT_CONTRACT_ID: AtomicI32 = AtomicI32::new(63_000);

struct StoreCategory {
    id: &'static str,
    name: &'static str,
    sort_order: i32,
}

#[derive(Clone)]
struct StoreProduct {
    category_id: &'static str,
    item_id: i32,
    name: String,
    price: i32,
    tag: Option<&'static str>,
}

const CATEGORIES: &[StoreCategory] = &[
    StoreCategory {
        id: "__BHS__TCAT__SUB__1",
        name: "Costumes",
        sort_order: 1,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__2",
        name: "Weapon Skins",
        sort_order: 2,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__3",
        name: "Accessories",
        sort_order: 3,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__4",
        name: "Mounts",
        sort_order: 4,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__5",
        name: "Pets",
        sort_order: 5,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__6",
        name: "Boxes & Emotes",
        sort_order: 6,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__7",
        name: "Consumables",
        sort_order: 7,
    },
];

const FALLBACK_PRODUCTS: &[(&str, i32, &str, Option<&str>)] = &[
    ("__BHS__TCAT__SUB__1", 21375, "Costume Style I", Some("NEW")),
    ("__BHS__TCAT__SUB__1", 21379, "Costume Style V", Some("HOT")),
    (
        "__BHS__TCAT__SUB__2",
        27387,
        "Twin Swords Skin",
        Some("NEW"),
    ),
    ("__BHS__TCAT__SUB__2", 27397, "Powerfists Skin", Some("HOT")),
    ("__BHS__TCAT__SUB__3", 424, "Headpiece Style I", Some("NEW")),
    (
        "__BHS__TCAT__SUB__3",
        60000,
        "Face Accessory II",
        Some("HOT"),
    ),
    ("__BHS__TCAT__SUB__4", 20, "Riding Skill: Bay Gelding", None),
    (
        "__BHS__TCAT__SUB__4",
        41,
        "Riding Skill: Fast White Stallion",
        Some("HOT"),
    ),
    ("__BHS__TCAT__SUB__7", 6550, "Minor Recovery Potable", None),
    (
        "__BHS__TCAT__SUB__7",
        200999,
        "Prime Battle Solution",
        Some("NEW"),
    ),
];

fn category_id_for(shop_category: &str) -> &'static str {
    match shop_category {
        "Costumes" => "__BHS__TCAT__SUB__1",
        "Weapon Skins" => "__BHS__TCAT__SUB__2",
        "Accessories" => "__BHS__TCAT__SUB__3",
        "Mounts" => "__BHS__TCAT__SUB__4",
        "Pets" => "__BHS__TCAT__SUB__5",
        "Boxes & Emotes" => "__BHS__TCAT__SUB__6",
        _ => "__BHS__TCAT__SUB__7",
    }
}

fn store_products(catalog: &RuntimeCatalog) -> Vec<StoreProduct> {
    let items = catalog.shop_items();
    if items.is_empty() {
        return FALLBACK_PRODUCTS
            .iter()
            .map(|&(category_id, item_id, name, tag)| StoreProduct {
                category_id,
                item_id,
                name: name.to_owned(),
                price: 0,
                tag,
            })
            .collect();
    }

    let mut seen = HashSet::with_capacity(items.len());
    let mut products = Vec::with_capacity(items.len());
    for item in items {
        let Ok(item_id) = i32::try_from(item.template_id) else {
            continue;
        };
        // The store charges nothing, so a token from here would make the shop that takes it
        // free as well (Legacy Essence, 206854, buys licences). So would a box with tokens
        // (Fashion Coupons in 182470). Bait brings tokens and experience.
        let is_kept =
            |item| catalog.items.is_token(item) || crate::handlers::fishing::is_bait(catalog, item);
        if item_id <= 0
            || is_kept(item.template_id)
            || catalog.box_may_give(item.template_id, is_kept)
        {
            continue;
        }
        let category_id = category_id_for(&item.shop_category);
        if !seen.insert((category_id, item_id)) {
            continue;
        }
        let tag = if item.source == "VIPShop" {
            Some("HOT")
        } else {
            None
        };
        products.push(StoreProduct {
            category_id,
            item_id,
            name: item.name.clone(),
            price: 0,
            tag,
        });
    }
    products
}

fn product_key(product: &StoreProduct) -> String {
    format!("{}\t{}", product.category_id, product.item_id)
}

fn find_by_key(catalog: &RuntimeCatalog, key: &str) -> Option<StoreProduct> {
    let products = store_products(catalog);
    if let Ok(item_id) = key.trim().parse::<i32>() {
        return products.into_iter().find(|p| p.item_id == item_id);
    }
    if let Some((_, raw_id)) = key.rsplit_once('\t')
        && let Ok(item_id) = raw_id.trim().parse::<i32>()
    {
        return products.into_iter().find(|p| p.item_id == item_id);
    }
    products.into_iter().find(|p| product_key(p) == key)
}

fn find_by_item(catalog: &RuntimeCatalog, item_id: i32) -> Option<StoreProduct> {
    store_products(catalog)
        .into_iter()
        .find(|p| p.item_id == item_id)
}

/// Serializes the full category and product stream for the native TERA Store.
pub fn catalog_frames(catalog: &RuntimeCatalog) -> io::Result<Vec<Vec<u8>>> {
    let products = store_products(catalog);
    let mut frames = Vec::with_capacity(CATEGORIES.len() + products.len() * 3 + 5);
    frames.push(S_INGAMESHOP_CATEGORY_BEGIN::default().encode()?);
    frames.push(
        S_INGAMESHOP_CATEGORY_DATA {
            CategoryId: ROOT_CATEGORY_ID.into(),
            ParentCategoryId: ROOT_CATEGORY_ID.into(),
            Name: "T-cat".into(),
            SortOrder: 2001,
            TabType: 0,
        }
        .encode()?,
    );
    for cat in CATEGORIES {
        frames.push(
            S_INGAMESHOP_CATEGORY_DATA {
                CategoryId: cat.id.into(),
                ParentCategoryId: ROOT_CATEGORY_ID.into(),
                Name: cat.name.into(),
                SortOrder: cat.sort_order,
                TabType: 0,
            }
            .encode()?,
        );
    }
    frames.push(S_INGAMESHOP_CATEGORY_END::default().encode()?);

    frames.push(S_INGAMESHOP_PRODUCT_BEGIN::default().encode()?);
    for (index, product) in products.iter().enumerate() {
        let key = product_key(product);
        let item_id_str = product.item_id.to_string();
        frames.push(
            S_INGAMESHOP_PRODUCT_DATA {
                ProductId: key.clone(),
                CategoryId: product.category_id.into(),
                // For `__BHS__TCAT__` products the client parses `_wtoi(Name)` to look up
                // the item icon, localized name, tooltip, and 3D preview from DataCenter.
                Name: item_id_str.clone(),
                Description: item_id_str.clone(),
                Icon: String::new(),
                StartDate: String::new(),
                EndDate: String::new(),
                DetailKey: key.clone(),
                Price: product.price,
                SortOrder: index as i32,
                SaleType: 0,
                OriginalPrice: product.price,
                StartTime: 1,
                EndTime: i32::MAX,
                PurchaseLimitType: 0,
                PurchaseLimitRemaining: 0,
                PurchaseLimitMax: 0,
            }
            .encode()?,
        );
        frames.push(
            S_INGAMESHOP_PRODUCT_ITEMID {
                ProductId: key.clone(),
                ItemId: item_id_str,
            }
            .encode()?,
        );
        if let Some(tag) = product.tag {
            frames.push(
                S_INGAMESHOP_PRODUCT_TAG {
                    ProductId: key,
                    Tag: tag.into(),
                }
                .encode()?,
            );
        }
    }
    frames.push(S_INGAMESHOP_PRODUCT_END::default().encode()?);
    Ok(frames)
}

/// Opens the native TERA Store contract (type 63) and streams categories and products.
pub fn open(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let id = NEXT_CONTRACT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.ingame_store = Some(id);
    let mut frames = vec![
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: visit.game_id(),
            Type: CONTRACT_TYPE,
            Id: id,
            ..Default::default()
        }
        .encode()?,
    ];
    frames.extend(catalog_frames(catalog)?);
    Ok(frames)
}

async fn deliver_purchase(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    product: &StoreProduct,
    quantity: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let item_id = product.item_id as u32;
    let amount = quantity.clamp(1, 99) as u32;
    let changed = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let Some(_) = store
            .grant_loot(owner, item_id, amount, 20_000_000)
            .map_err(io::Error::other)?
        else {
            return Ok(None);
        };
        let after = inventory::bag_snapshot(store, owner)?;
        Ok(Some(inventory::changed_slots(&before, &after)))
    })
    .await?;
    let Some(slots) = changed else {
        return system_message("SMT_INVEN_FULL", &[]);
    };
    let mut frames = vec![loot_item_popup(
        &catalog,
        &visit.character().Name,
        item_id,
        amount as i32,
    )?];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    frames.extend(inventory::changed_slot_frame(slots)?);
    Ok(frames)
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let contract_type = C_REQUEST_CONTRACT::decode(packet)?.Type;
            if contract_type == CONTRACT_TYPE {
                return Ok(Some(open(&catalog, visit)?));
            }
            if contract_type == dressing_room::CONTRACT_TYPE {
                return dressing_room::open(&catalog, visit).map(Some);
            }
            Ok(None)
        }
        opcode::C_STYLE_SHOP_BUY_REPUTATION_ITEM => {
            let item = C_STYLE_SHOP_BUY_REPUTATION_ITEM::decode(packet)?.ItemId;
            dressing_room::buy(db, catalog, visit, item).await.map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type == dressing_room::CONTRACT_TYPE {
                return dressing_room::cancel(visit, request.Id).map(Some);
            }
            if request.Type != CONTRACT_TYPE {
                return Ok(None);
            }
            if visit.contracts.ingame_store == Some(request.Id) {
                visit.contracts.ingame_store = None;
                return Ok(Some(vec![
                    S_CANCEL_CONTRACT {
                        SenderId: visit.game_id(),
                        Type: CONTRACT_TYPE,
                        Id: request.Id,
                        ..Default::default()
                    }
                    .encode()?,
                ]));
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_SHOW_AWESOMIUMWEB_SHOP => Ok(Some(open(&catalog, visit)?)),
        opcode::C_REQUEST_INGAMESTORE_PRODUCT_LIST => Ok(Some(catalog_frames(&catalog)?)),
        opcode::C_REQUEST_INGAMESTORE_PRODUCT_DETAIL => {
            let req = C_REQUEST_INGAMESTORE_PRODUCT_DETAIL::decode(packet)?;
            let (text, found) = match find_by_key(&catalog, &req.ProductId) {
                Some(product) => (product.name, true),
                None => (String::new(), false),
            };
            Ok(Some(vec![
                S_REQUEST_INGAMESTORE_PRODUCT_DETAIL {
                    DetailText: text,
                    Success: found,
                }
                .encode()?,
            ]))
        }
        opcode::C_BUY_INGAMESTORE_TCATPRODUCT => {
            let req = C_BUY_INGAMESTORE_TCATPRODUCT::decode(packet)?;
            if visit.contracts.ingame_store != Some(req.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let Some(product) = find_by_item(&catalog, req.ProductId) else {
                return Ok(Some(Vec::new()));
            };
            Ok(Some(
                deliver_purchase(db, catalog, visit, &product, req.Quantity).await?,
            ))
        }
        opcode::C_BUY_INGAMESTORE_MONEYPRODUCT => {
            let req = C_BUY_INGAMESTORE_MONEYPRODUCT::decode(packet)?;
            if visit.contracts.ingame_store != Some(req.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let Some(product) = find_by_key(&catalog, &req.ProductId) else {
                return Ok(Some(Vec::new()));
            };
            Ok(Some(
                deliver_purchase(db, catalog, visit, &product, req.Quantity).await?,
            ))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_store_gives_no_tokens_and_no_bait_away_not_even_in_boxes() {
        let directory = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            std::fs::write(directory.path().join(name), text).unwrap();
        };
        let product = |id: u32| {
            format!(
                r#"{{"TemplateId":{id},"Name":"","ShopCategory":"Consumables","RawCategory":"",
                    "Source":"","Price":1,"Amount":1,"RareGrade":0,"Icon":"","Tooltip":""}}"#
            )
        };
        file(
            "shop_items.json",
            &format!("[{}]", [1, 2, 3, 4, 5].map(product).join(",")),
        );
        file(
            "item_use.json",
            r#"[{"TemplateId":1,"Name":"","Category":"","CombatItemType":"MEDAL_USEABLE",
                "LinkSkillId":0,"VehicleId":0,"Abnormalities":[]},
                {"TemplateId":5,"Name":"","Category":"fishing","CombatItemType":"DISPOSAL",
                "LinkSkillId":0,"VehicleId":0,"Abnormalities":[70285]}]"#,
        );
        file(
            "abnormalities.json",
            r#"[{"Id":70285,"DurationMs":1000,"TooltipValues":[{"EffectType":362,"Value":5.0}]}]"#,
        );
        file(
            "boxes.json",
            r#"[{"Id":2,"Kind":"Window","Fixed":[[[1,0,0],[[1,300]]]]},
                {"Id":3,"Kind":"Window","Fixed":[[[0,0,0],[[4,1]]]]}]"#,
        );
        let catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        let products = store_products(&catalog);
        let ids: Vec<_> = products.iter().map(|product| product.item_id).collect();
        assert_eq!(ids, [3, 4]);
        assert!(find_by_item(&catalog, 2).is_none());
    }
}
