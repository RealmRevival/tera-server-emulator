// SPDX-License-Identifier: AGPL-3.0-only
//! The guild finder: guilds by name, words of the introduction, size, level, way to join and play
//! style, page by page. The client sends the filters once and then only page numbers.

use std::time::Duration;

use tera_database::{FoundGuild, GuildSearch, JoinMethod};

use super::*;

/// Lines of the client's list.
const PER_PAGE: usize = 6;
/// The client's field for keywords holds no more.
const KEYWORDS: usize = 30;
/// The play styles of the client's three boxes.
const PLAY_STYLES: i32 = 7;
/// The shortest time between two searches of one player, as at the trade broker. It counts from
/// the last answer.
const PAUSE: Duration = Duration::from_millis(250);

pub(super) async fn dispatch(
    ctx: &ServerContext,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Frames> {
    let page = if code == opcode::C_REQUEST_GUILD_LIST {
        let request = C_REQUEST_GUILD_LIST::decode(packet)?;
        let Some(search) = filters(request, &ctx.catalog.guild_rules) else {
            return Ok(Vec::new());
        };
        ctx.players.lock().guilds.set_search(player, search);
        1
    } else {
        C_REQUEST_GUILD_LIST_PAGE::decode(packet)?.Page
    };
    let last = ctx.players.lock().guilds.searched(player);
    if let Some(last) = last {
        tokio::time::sleep_until(last + PAUSE).await;
    }
    let answer = in_hall(ctx, move |hall| {
        let search = hall.players.lock().guilds.search(player);
        let found = hall.store.search_guilds(player, &search);
        list(&found.map_err(io::Error::other)?, page)
    })
    .await?;
    ctx.players.lock().guilds.note_search(player);
    Ok(vec![answer])
}

/// What a request looks for, or `None` when the client could not have sent it.
fn filters(request: C_REQUEST_GUILD_LIST, rules: &GuildRules) -> Option<GuildSearch> {
    let accounts = match request.Size {
        -1 => None,
        size => Some(rules.accounts_of(size)?),
    };
    let join_method = match request.JoinMethod {
        0 => None,
        method => Some(JoinMethod::from_id(method)?),
    };
    let fits = (0..=tera_assets::max_level()).contains(&request.Level)
        && (0..=PLAY_STYLES).contains(&request.PlayStyle)
        && request.Keywords.encode_utf16().count() <= KEYWORDS;
    fits.then_some(GuildSearch {
        keywords: request.Keywords,
        level: request.Level,
        accounts,
        join_method,
        play_style: request.PlayStyle,
    })
}

fn list(found: &[FoundGuild], page: i32) -> io::Result<Vec<u8>> {
    let pages = found.len().div_ceil(PER_PAGE);
    let page = usize::try_from(page).unwrap_or(1).clamp(1, pages.max(1));
    let shown = found.iter().skip((page - 1) * PER_PAGE).take(PER_PAGE);
    S_REPLY_GUILD_LIST {
        Guilds: shown
            .map(|guild| FoundGuildEntry {
                Name: guild.name.clone(),
                Introduction: guild.recruiting.introduction.clone(),
                GuildId: guild.id,
                Accounts: guild.accounts,
                JoinMethod: guild.recruiting.join_method as i32,
                PlayStyle: guild.recruiting.play_style,
                MinLevel: guild.recruiting.min_level,
                MaxLevel: guild.recruiting.max_level,
                ..Default::default()
            })
            .collect(),
        Page: page as i32,
        Pages: pages as i32,
        ..Default::default()
    }
    .encode()
}
