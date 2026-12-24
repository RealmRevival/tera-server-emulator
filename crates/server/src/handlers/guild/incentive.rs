// SPDX-License-Identifier: AGPL-3.0-only
//! The window with which a guild master shares out funds to the members (contract 84). The client
//! knows the percentages a guild of its size may choose; the store checks everything again when
//! it pays.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_assets::constant;
use tera_database::{IncentiveRefusal, IncentiveRules, NewParcel};

use super::*;

pub(super) const CONTRACT: i32 = 84;
static NEXT_ID: AtomicI32 = AtomicI32::new(90_000);

fn rules() -> IncentiveRules {
    let number = |name| constant(name) as i64;
    IncentiveRules {
        days: number("guild_incentive_days"),
        fee_percent: number("guild_incentive_fee_percent"),
        leader_shares: number("guild_incentive_leader_shares"),
        member_shares: number("guild_incentive_member_shares"),
        fund_copper: number("guild_fund_copper"),
    }
}

/// The percentage the client means with `rate`, which it makes of whole ones.
fn percent(rate: f32) -> i64 {
    (f64::from(rate) * 100.0).round() as i64
}

/// Closes the window.
pub(super) fn closed(player: i32, id: i32) -> io::Result<Frames> {
    let closed = S_CANCEL_CONTRACT {
        SenderId: crate::online::game_id(player),
        RecipientId: 0,
        Type: CONTRACT,
        Id: id,
    };
    Ok(vec![closed.encode()?])
}

impl Hall<'_> {
    /// Opens the window for a guild master whose guild has funds.
    pub(super) fn open_incentive(&self, player: i32) -> io::Result<Frames> {
        let refusal = match self.store.guild_funds(player).map_err(io::Error::other)? {
            Err(_) => "SMT_GUILD_STORE_FAIL_AUTHORITY",
            Ok((_, funds)) if funds < 1 => "SMT_GUILD_STORE_FAIL_GUILD_MONEY",
            Ok(_) => {
                let window = S_REQUEST_CONTRACT {
                    SenderName: self.name(player)?,
                    SenderId: crate::online::game_id(player),
                    Type: CONTRACT,
                    Id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    ..Default::default()
                };
                return Ok(vec![window.encode()?]);
            }
        };
        system_message(refusal, &[])
    }

    /// Shares out funds, tells the guild, and shows the mail to those who are online.
    pub(super) fn share_funds(
        &mut self,
        player: i32,
        request: &C_REQUEST_GUILD_INCENTIVE,
    ) -> io::Result<Frames> {
        let mut answer = closed(player, request.ContractId)?;
        let own = self.store.guild_of(player).map_err(io::Error::other)?;
        if own != Some(request.GuildId) {
            answer.extend(system_message("SMT_GUILD_INCENTIVE_FAIL", &[])?);
            return Ok(answer);
        }
        let (sender, now) = (self.name(player)?, self.now());
        let letter = NewParcel {
            sender: &sender,
            title: "Guild Funds Distribution",
            body: "Your share of the guild funds.",
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        let sizes = &self.catalog.guild_rules;
        let allowed = |accounts| tera_assets::guild_incentive_percent(sizes.size(accounts));
        let share = percent(request.Rate);
        let shared = self
            .store
            .share_guild_funds(player, share, rules(), allowed, &letter, now)
            .map_err(io::Error::other)?;
        let shared = match shared {
            Ok(shared) => shared,
            Err(refusal) => {
                let refusal = match refusal {
                    IncentiveRefusal::NoAuthority => "SMT_GUILD_STORE_FAIL_AUTHORITY",
                    IncentiveRefusal::TooSoon => "SMT_GUILD_INCENTIVE_FAIL_COOLTIME",
                    IncentiveRefusal::Rate => "SMT_GUILD_INCENTIVE_FAIL_RATE",
                    IncentiveRefusal::NoFunds => "SMT_GUILD_STORE_FAIL_GUILD_MONEY",
                };
                answer.extend(system_message(refusal, &[])?);
                return Ok(answer);
            }
        };
        let left = S_GUILD_MONEY_INFO_CHANGED {
            GuildId: shared.guild,
            Funds: shared.funds,
        };
        let mut news = vec![left.encode()?];
        news.extend(system_message("SMT_GUILD_INCENTIVE_SUCCESS", &[])?);
        self.tell_guild(shared.guild, &news, None);
        for (receiver, _) in shared.paid {
            let waiting = self.store.waiting_parcels(receiver);
            let (unread, inside) = waiting.map_err(io::Error::other)?;
            let mail = S_PARCEL_READ_RECV_STATUS {
                Unread: unread,
                ReadUnclaimed: inside,
                Silent: false,
            };
            self.tell(receiver, &[mail.encode()?]);
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_of_the_client_is_a_whole_percentage() {
        for whole in 0..=100 {
            assert_eq!(percent((f64::from(whole) * 0.01) as f32), i64::from(whole));
        }
        // Nothing made up gets through as an allowed one.
        for made_up in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.2, 20.0] {
            let allowed = tera_assets::guild_incentive_percent(0);
            assert!(!allowed.contains(&percent(made_up)));
        }
    }
}
