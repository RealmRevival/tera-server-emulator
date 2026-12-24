// SPDX-License-Identifier: AGPL-3.0-only
//! The menu over the name of a player, in the party window and in the chat. The client builds it
//! and asks the server only who that is: it offers an invitation to a player without a party and
//! one to a player without a guild.
//!
//! Numbers of characters count up, so a client could ask for everybody. By number it hears only
//! of players it knows already.

use std::{collections::HashSet, io};

use tera_database::CharacterCard;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{persistence::with_database, session::ServerContext};

/// The players a client has seen: near it, in the chat, or in a list it got.
#[derive(Default)]
pub(crate) struct SeenPlayers(HashSet<i32>);

impl SeenPlayers {
    /// More than anybody asks about. Then it starts over.
    const MOST: usize = 10_000;

    /// Notes whom a frame to the client names.
    pub(crate) fn note(&mut self, frame: &[u8]) {
        let Ok(code) = tera_protocol::field_u16(frame, 2) else {
            return;
        };
        match code {
            opcode::S_SPAWN_USER => self.add(S_SPAWN_USER::decode(frame).map(|user| user.PlayerId)),
            opcode::S_CHAT => self.add(S_CHAT::decode(frame).map(|line| line.GameId as u32)),
            opcode::S_WHISPER => self.add(S_WHISPER::decode(frame).map(|line| line.GameId as u32)),
            opcode::S_OTHER_USER_APPLY_PARTY => {
                self.add(S_OTHER_USER_APPLY_PARTY::decode(frame).map(|user| user.PlayerId));
            }
            opcode::S_PARTY_MATCH_LINK => {
                self.add(S_PARTY_MATCH_LINK::decode(frame).map(|link| link.PlayerId));
            }
            opcode::S_SHOW_PARTY_MATCH_INFO => {
                for listing in S_SHOW_PARTY_MATCH_INFO::decode(frame)
                    .into_iter()
                    .flat_map(|page| page.Listings)
                {
                    self.add(Ok(listing.LeaderPlayerId));
                }
            }
            opcode::S_PARTY_MEMBER_INFO => {
                for member in S_PARTY_MEMBER_INFO::decode(frame)
                    .into_iter()
                    .flat_map(|party| party.Members)
                {
                    self.add(Ok(member.PlayerId));
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, player: io::Result<u32>) {
        let Some(id) = player.ok().and_then(|id| i32::try_from(id).ok()) else {
            return;
        };
        if self.0.len() >= Self::MOST {
            self.0.clear();
        }
        if id > 0 {
            self.0.insert(id);
        }
    }

    pub(crate) fn contains(&self, id: i32) -> bool {
        self.0.contains(&id)
    }
}

/// Whom the client asks about.
enum Asked {
    Name(String),
    Id(i32),
}

/// Who the player is, also far away or offline. Nobody answers for a character that does not
/// exist or that `player` may not ask about.
pub(crate) async fn dispatch(
    ctx: &ServerContext,
    (player, seen): (i32, &SeenPlayers),
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<u8>>> {
    let (asked, kind, server) = if code == opcode::C_ASK_INTERACTIVE_BY_DBID {
        let request = C_ASK_INTERACTIVE_BY_DBID::decode(packet)?;
        let Ok(id) = i32::try_from(request.PlayerId) else {
            return Ok(None);
        };
        (Asked::Id(id), request.Type, request.ServerId)
    } else {
        let request = C_ASK_INTERACTIVE::decode(packet)?;
        (Asked::Name(request.Name), request.Type, request.ServerId)
    };
    if let Asked::Id(id) = asked {
        let member = |party: &[crate::online::Player]| party.iter().any(|member| member.id == id);
        let near = id == player || seen.contains(id) || member(ctx.parties.lock().members(player));
        let known = near
            || with_database(ctx.db.clone(), move |db| {
                db.knows(player, id).map_err(io::Error::other)
            })
            .await?;
        if !known {
            return Ok(None);
        }
    }
    let online = match &asked {
        Asked::Name(name) => crate::online::find_player(&ctx.players, name),
        Asked::Id(id) => ctx.players.lock().players.get(id).cloned(),
    };
    let (card, has_party, has_guild) = if let Some(player) = online {
        let has_party = !ctx.parties.lock().members(player.id).is_empty();
        let has_guild = ctx.players.lock().guilds.tag(player.id).is_some();
        let card = CharacterCard {
            id: player.id,
            name: player.name,
            gender: player.gender,
            race: player.race,
            class: player.class,
            level: player.level,
        };
        (card, has_party, has_guild)
    } else {
        let stored = with_database(ctx.db.clone(), move |db| {
            let id = match asked {
                Asked::Name(name) => db.character_named(&name).map_err(io::Error::other)?,
                Asked::Id(id) => Some(id),
            };
            id.map_or(Ok(None), |id| db.character_card(id))
                .map_err(io::Error::other)
        })
        .await?;
        let Some(card) = stored else {
            return Ok(None);
        };
        // Nobody can invite a player who is not there, so the client must not offer it.
        (card, true, true)
    };
    let template = crate::world::player_template_id(card.race, card.gender, card.class);
    let answer = S_ANSWER_INTERACTIVE {
        Name: card.name,
        Type: kind,
        PlayerId: card.id as u32,
        TemplateId: template as i32,
        Level: card.level,
        HasParty: has_party,
        HasGuild: has_guild,
        ServerId: server,
    };
    Ok(Some(answer.encode()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_is_shown_or_heard_is_known() {
        let mut seen = SeenPlayers::default();
        let listing = PartyMatchListing {
            LeaderPlayerId: 7,
            ..Default::default()
        };
        let member = PartyInfoMember {
            PlayerId: 8,
            ..Default::default()
        };
        for frame in [
            S_SPAWN_USER {
                PlayerId: 5,
                ..Default::default()
            }
            .encode(),
            S_CHAT {
                GameId: crate::online::game_id(6),
                ..Default::default()
            }
            .encode(),
            S_PARTY_MATCH_LINK {
                PlayerId: 10,
                ..Default::default()
            }
            .encode(),
            S_SHOW_PARTY_MATCH_INFO {
                Listings: vec![listing],
                ..Default::default()
            }
            .encode(),
            S_PARTY_MEMBER_INFO {
                Members: vec![member],
                ..Default::default()
            }
            .encode(),
            // The server itself, and what has nothing to do with players.
            S_CHAT::default().encode(),
            S_DESPAWN_USER {
                GameId: crate::online::game_id(9),
                ..Default::default()
            }
            .encode(),
            Ok(vec![1]),
        ] {
            seen.note(&frame.unwrap());
        }
        let known = (0..20).filter(|&id| seen.contains(id));
        assert_eq!(Vec::from_iter(known), [5, 6, 7, 8, 10]);
        for id in 0..=SeenPlayers::MOST as u32 {
            seen.add(Ok(id));
        }
        assert!(seen.0.len() <= SeenPlayers::MOST);
    }
}
