// SPDX-License-Identifier: AGPL-3.0-only
//! The menu over the name of a player, in the party window and in the chat. The client builds it
//! and asks the server only who that is: it offers an invitation to a player without a party and
//! one to a player without a guild.

use std::io;

use tera_database::CharacterCard;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{persistence::with_database, session::ServerContext};

/// Whom the client asks about.
enum Asked {
    Name(String),
    Id(i32),
}

/// Who the player is, also far away or offline. Nobody answers for a character that does not
/// exist.
pub async fn dispatch(
    ctx: &ServerContext,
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
