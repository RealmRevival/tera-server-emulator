// SPDX-License-Identifier: AGPL-3.0-only
//! Items that change how a character or its clothes look.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a voucher changes (`ItemData@combatItemType`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LookVoucher {
    Name,
    Appearance,
    Race,
    Gender,
}

impl LookVoucher {
    pub(crate) fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "CHANGE_NAME" => Self::Name,
            "CHANGE_LOOKS" => Self::Appearance,
            "CHANGE_RACE" => Self::Race,
            "CHANGE_GENDER" => Self::Gender,
            _ => return None,
        })
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Looks {
    #[serde(default)]
    pub(crate) vouchers: BTreeMap<u32, LookVoucher>,
}

impl Looks {
    pub fn voucher(&self, item: u32) -> Option<LookVoucher> {
        self.vouchers.get(&item).copied()
    }
}
