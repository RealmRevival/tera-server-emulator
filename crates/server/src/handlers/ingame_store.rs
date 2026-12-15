// SPDX-License-Identifier: AGPL-3.0-only
//! Native TERA Store (`ContractInGameShop`, contract type 63) with categorized cosmetics,
//! mounts, consumables, and built-in 3D character preview (`S_INGAMESHOP_PRODUCT_ITEMID`).

use std::{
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

struct StoreProduct {
    category_id: &'static str,
    item_id: i32,
    name: &'static str,
    description: &'static str,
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
        name: "Head & Face",
        sort_order: 3,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__4",
        name: "Wings & Back",
        sort_order: 4,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__5",
        name: "Mounts",
        sort_order: 5,
    },
    StoreCategory {
        id: "__BHS__TCAT__SUB__6",
        name: "Consumables",
        sort_order: 6,
    },
];

const PRODUCTS: &[StoreProduct] = &[
    // Costumes (style_body — 3D preview supported natively by the client)
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21375,
        name: "Costume Style I",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: Some("NEW"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21376,
        name: "Costume Style II",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21377,
        name: "Costume Style III",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21378,
        name: "Costume Style IV",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21379,
        name: "Costume Style V",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21380,
        name: "Costume Style VI",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21381,
        name: "Costume Style VII",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__1",
        item_id: 21382,
        name: "Costume Style VIII",
        description: "Cosmetic body costume. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    // Weapon Skins (one per class)
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27387,
        name: "Twin Swords Skin",
        description: "Cosmetic Twin Swords skin for Warrior.",
        price: 0,
        tag: Some("NEW"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27388,
        name: "Lance Skin",
        description: "Cosmetic Lance skin for Lancer.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27389,
        name: "Greatsword Skin",
        description: "Cosmetic Greatsword skin for Slayer.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27390,
        name: "Axe Skin",
        description: "Cosmetic Axe skin for Berserker.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27391,
        name: "Disc Skin",
        description: "Cosmetic Disc skin for Sorcerer.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27392,
        name: "Bow Skin",
        description: "Cosmetic Bow skin for Archer.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27393,
        name: "Staff Skin",
        description: "Cosmetic Staff skin for Priest.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27394,
        name: "Scepter Skin",
        description: "Cosmetic Scepter skin for Mystic.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27395,
        name: "Scythes Skin",
        description: "Cosmetic Scythes skin for Reaper.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27396,
        name: "Arcannon Skin",
        description: "Cosmetic Arcannon skin for Gunner.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27397,
        name: "Powerfists Skin",
        description: "Cosmetic Powerfists skin for Brawler.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 27398,
        name: "Shuriken Skin",
        description: "Cosmetic Shuriken skin for Ninja.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__2",
        item_id: 56071,
        name: "Runeglaive Skin",
        description: "Cosmetic Runeglaive skin for Valkyrie.",
        price: 0,
        tag: None,
    },
    // Head & Face (style_hair / style_face)
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 424,
        name: "Headpiece Style I",
        description: "Cosmetic head accessory. Click to preview in 3D.",
        price: 0,
        tag: Some("NEW"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 27413,
        name: "Headpiece Style II",
        description: "Cosmetic head accessory. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 27420,
        name: "Headpiece Style III",
        description: "Cosmetic head accessory. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 27414,
        name: "Face Accessory I",
        description: "Cosmetic face accessory. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 60000,
        name: "Face Accessory II",
        description: "Cosmetic face accessory. Click to preview in 3D.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__3",
        item_id: 60001,
        name: "Face Accessory III",
        description: "Cosmetic face accessory. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    // Wings & Back (style_back / style_foot_print)
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__4",
        item_id: 19295,
        name: "Back Accessory I",
        description: "Cosmetic back slot item. Click to preview in 3D.",
        price: 0,
        tag: Some("NEW"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__4",
        item_id: 27376,
        name: "Back Accessory II",
        description: "Cosmetic back slot item. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__4",
        item_id: 27377,
        name: "Back Accessory III",
        description: "Cosmetic back slot item. Click to preview in 3D.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__4",
        item_id: 60825,
        name: "Back Accessory IV",
        description: "Cosmetic back slot item. Click to preview in 3D.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__4",
        item_id: 99507,
        name: "Footprint Trail",
        description: "Cosmetic footprint effect.",
        price: 0,
        tag: None,
    },
    // Mounts
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 20,
        name: "Riding Skill: Bay Gelding",
        description: "Teaches the Bay Gelding mount.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 21,
        name: "Riding Skill: Fast Bay Gelding",
        description: "Teaches the Fast Bay Gelding mount.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 41,
        name: "Riding Skill: Fast White Stallion",
        description: "Teaches the Fast White Stallion mount.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 166,
        name: "Riding Skill: Arcadian Dapple",
        description: "Teaches the Arcadian Dapple mount.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 168,
        name: "Riding Skill: Velikan Gray",
        description: "Teaches the Velikan Gray mount.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__5",
        item_id: 170,
        name: "Riding Skill: Blue Roan",
        description: "Teaches the Blue Roan mount.",
        price: 0,
        tag: None,
    },
    // Consumables
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__6",
        item_id: 6550,
        name: "Minor Recovery Potable",
        description: "Restores HP.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__6",
        item_id: 6560,
        name: "Minor Replenishment Potable",
        description: "Restores MP.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__6",
        item_id: 143,
        name: "Velika Teleport Scroll",
        description: "Teleports you to Velika.",
        price: 0,
        tag: None,
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__6",
        item_id: 152898,
        name: "Everful Nostrum",
        description: "Combat utility nostrum.",
        price: 0,
        tag: Some("HOT"),
    },
    StoreProduct {
        category_id: "__BHS__TCAT__SUB__6",
        item_id: 200999,
        name: "Prime Battle Solution",
        description: "Grants combat buffs for 30 minutes.",
        price: 0,
        tag: Some("NEW"),
    },
];

fn product_key(product: &StoreProduct) -> String {
    format!("{}\t{}", product.category_id, product.item_id)
}

fn find_by_key(key: &str) -> Option<&'static StoreProduct> {
    if let Ok(item_id) = key.trim().parse::<i32>() {
        return PRODUCTS.iter().find(|p| p.item_id == item_id);
    }
    PRODUCTS.iter().find(|p| product_key(p) == key)
}

fn find_by_item(item_id: i32) -> Option<&'static StoreProduct> {
    PRODUCTS.iter().find(|p| p.item_id == item_id)
}

/// Serializes the full category and product stream for the native TERA Store.
pub fn catalog_frames() -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::with_capacity(CATEGORIES.len() + PRODUCTS.len() * 3 + 5);
    frames.push(S_INGAMESHOP_CATEGORY_BEGIN::default().encode()?);
    frames.push(
        S_INGAMESHOP_CATEGORY_DATA {
            CategoryId: ROOT_CATEGORY_ID.into(),
            ParentCategoryId: ROOT_CATEGORY_ID.into(),
            Name: "TERA Store".into(),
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
    for (index, product) in PRODUCTS.iter().enumerate() {
        let key = product_key(product);
        frames.push(
            S_INGAMESHOP_PRODUCT_DATA {
                ProductId: key.clone(),
                CategoryId: product.category_id.into(),
                Name: product.name.into(),
                Description: product.description.into(),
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
                ItemId: product.item_id.to_string(),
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
pub fn open(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let id = NEXT_CONTRACT_ID.fetch_add(1, Ordering::Relaxed);
    visit.ingame_store_contract = Some(id);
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
    frames.extend(catalog_frames()?);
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
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT_TYPE {
                return Ok(None);
            }
            Ok(Some(open(visit)?))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT_TYPE {
                return Ok(None);
            }
            if visit.ingame_store_contract == Some(request.Id) {
                visit.ingame_store_contract = None;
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
        opcode::C_SHOW_AWESOMIUMWEB_SHOP => Ok(Some(open(visit)?)),
        opcode::C_REQUEST_INGAMESTORE_PRODUCT_LIST => Ok(Some(catalog_frames()?)),
        opcode::C_REQUEST_INGAMESTORE_PRODUCT_DETAIL => {
            let req = C_REQUEST_INGAMESTORE_PRODUCT_DETAIL::decode(packet)?;
            let (text, found) = match find_by_key(&req.ProductId) {
                Some(product) => (product.description.to_owned(), true),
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
            if visit.ingame_store_contract != Some(req.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let Some(product) = find_by_item(req.ProductId) else {
                return Ok(Some(Vec::new()));
            };
            Ok(Some(
                deliver_purchase(db, catalog, visit, product, req.Quantity).await?,
            ))
        }
        opcode::C_BUY_INGAMESTORE_MONEYPRODUCT => {
            let req = C_BUY_INGAMESTORE_MONEYPRODUCT::decode(packet)?;
            if visit.ingame_store_contract != Some(req.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let Some(product) = find_by_key(&req.ProductId) else {
                return Ok(Some(Vec::new()));
            };
            Ok(Some(
                deliver_purchase(db, catalog, visit, product, req.Quantity).await?,
            ))
        }
        _ => Ok(None),
    }
}
