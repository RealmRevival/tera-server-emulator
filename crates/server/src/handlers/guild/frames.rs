// SPDX-License-Identifier: AGPL-3.0-only
//! What the client is shown of a guild.

use std::io;

use tera_database::{Guild, GuildEntry, GuildEvent, GuildMember, GuildRank};
use tera_datacenter::GuildRules;
use tera_protocol::{packets::*, sysmsg, wire::Packet};

use crate::guild::{Guilds, OFFLINE, ONLINE};

/// `S_GUILD_INFO@Kind` of a frame nobody asked for.
pub(super) const CHANGED: i32 = 0;
/// Members in one `S_GUILD_MEMBER_LIST`.
const MEMBERS_PER_PAGE: usize = 31;
const INVITATIONS_PER_PAGE: usize = 8;

/// The line of the log for `entry`, which the client writes in its own language.
pub(super) fn log_text(entry: &GuildEntry) -> String {
    let (text, values): (&str, &[&str]) = match entry.event {
        GuildEvent::Founded => ("SMT_GUILDLOG_CREATE_GUILD", &[]),
        GuildEvent::Joined => ("SMT_GUILDLOG_ADD_MEMBER", &["UserName"]),
        GuildEvent::Left => ("SMT_GUILDLOG_LEAVE_GUILD", &["UserName"]),
        GuildEvent::Banished => ("SMT_GUILDLOG_BAN", &["UserName"]),
        GuildEvent::RankAdded => ("SMT_GUILDLOG_CREATE_GROUP", &["GroupName"]),
        GuildEvent::RankRemoved => ("SMT_GUILDLOG_DESTROY_GROUP", &["GroupName"]),
        GuildEvent::NewLeader => ("SMT_GUILDLOG_CHANGE_CHIEF", &["UserName"]),
        GuildEvent::RankGiven => ("SMT_GUILDLOG_CHANGE_GROUP", &["UserName", "GroupName"]),
        GuildEvent::Announcement => ("SMT_GUILDLOG_CHANGE_ANNOUNCE", &["UserName"]),
        GuildEvent::Incentive => (
            "SMT_GUILDLOG_CHANGE_GUILD_MONEY_BY_INCENTIVE",
            &["UserName"],
        ),
        GuildEvent::WarDeclared => ("SMT_GUILDLOG_WAR_DECLARE", &["GuildName1", "GuildMoney"]),
        GuildEvent::WarSurrendered => ("SMT_GUILDLOG_WAR_SURRENDER", &["GuildName1", "GuildMoney"]),
        GuildEvent::WarWithdrawn => ("SMT_GUILDLOG_WAR_WITHDRAW", &["GuildName1", "Name"]),
        GuildEvent::Recruiting => ("SMT_GUILDLOG_CHANGE_PROMOTION", &["UserName"]),
    };
    let about = entry.about.iter().map(String::as_str);
    let mut values: Vec<_> = values.iter().copied().zip(about).collect();
    if matches!(
        entry.event,
        GuildEvent::WarDeclared | GuildEvent::WarSurrendered
    ) {
        values.push(("Name", &entry.by));
    }
    let line = sysmsg::format(text, &values);
    format!("@guild:{}", line.trim_start_matches('@'))
}

/// The guild as `viewer` sees it. Whoever is no member gets what the page of a guild shows, and
/// nothing of what the guild keeps to itself: announcement, ranks and their rights, funds,
/// experience, and who is online.
pub(super) fn info(
    guild: &Guild,
    rules: &GuildRules,
    guilds: &Guilds,
    account_limit: u32,
    viewer: i32,
    kind: i32,
) -> io::Result<Vec<u8>> {
    let accounts = guild.accounts();
    let page = S_GUILD_INFO {
        Name: guild.name.clone(),
        LeaderName: guild.leader_name().into(),
        GuildId: guild.id,
        Founded: guild.founded,
        Level: guild.level,
        NextLevelExp: rules.next_level_exp(guild.level),
        Size: rules.size(accounts),
        Characters: guild.members.len() as i32,
        Accounts: accounts as i32,
        AccountLimit: account_limit as i32,
        Introduction: guild.recruiting.introduction.clone(),
        Emblem: guild.emblem.clone(),
        PlayStyle: guild.recruiting.play_style,
        MinLevel: guild.recruiting.min_level,
        MaxLevel: guild.recruiting.max_level,
        JoinMethod: guild.recruiting.join_method as i32,
        Kind: kind,
        ..Default::default()
    };
    let Some(member) = guild.member(viewer) else {
        return page.encode();
    };
    let online = guild
        .members
        .iter()
        .filter(|member| guilds.is_online(member.id))
        .count();
    S_GUILD_INFO {
        Ranks: guild
            .ranks
            .iter()
            .map(|rank| GuildRankEntry {
                Name: rank.name.clone(),
                Id: rank.id,
                Authority: rank.authority,
            })
            .collect(),
        Announcement: guild.announcement.clone(),
        RankName: guild.rank_name(member.rank).into(),
        LeaderId: guild.leader,
        Exp: guild.exp,
        Funds: guild.funds,
        Online: online as i32,
        ..page
    }
    .encode()
}

/// The member list in pages. `open` brings the window's member tab up.
pub(super) fn members(
    guild: &Guild,
    rules: &GuildRules,
    guilds: &Guilds,
    now: i64,
    open: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let accounts = guild.accounts();
    let pages = guild.members.chunks(MEMBERS_PER_PAGE);
    let last = pages.len().saturating_sub(1);
    pages
        .enumerate()
        .map(|(page, members)| {
            S_GUILD_MEMBER_LIST {
                Members: members
                    .iter()
                    .map(|member| entry(member, guilds, now))
                    .collect(),
                Guild: guild.name.clone(),
                LeaderName: guild.leader_name().into(),
                GuildId: guild.id,
                LeaderId: guild.leader,
                Level: guild.level,
                Exp: guild.exp,
                NextLevelExp: rules.next_level_exp(guild.level),
                Funds: guild.funds,
                Characters: guild.members.len() as i32,
                Accounts: accounts as i32,
                Size: rules.size(accounts),
                Founded: guild.founded,
                LastPage: page == last,
                FirstPage: page == 0,
                OpenWindow: open,
            }
            .encode()
        })
        .collect()
}

fn entry(member: &GuildMember, guilds: &Guilds, now: i64) -> GuildMemberEntry {
    let [world, guard, section] = member.place;
    let online = guilds.is_online(member.id);
    GuildMemberEntry {
        Name: member.name.clone(),
        PlayerId: member.id,
        WorldId: world,
        GuardId: guard,
        SectionId: section,
        RankId: member.rank,
        Level: member.level,
        Race: member.race,
        Class: member.class,
        Gender: member.gender,
        Status: if online { ONLINE } else { OFFLINE },
        LastOnline: if online {
            0
        } else {
            (now - member.last_online).max(0)
        },
        Contribution: i32::try_from(member.contribution).unwrap_or(i32::MAX),
        TotalContribution: member.total_contribution,
        ..Default::default()
    }
}

/// Someone who just joined, maybe while offline.
pub(super) fn added(member: &GuildMember, status: i32) -> io::Result<Vec<u8>> {
    let [world, guard, section] = member.place;
    S_ADD_GUILD_MEMBER {
        Name: member.name.clone(),
        PlayerId: member.id,
        WorldId: world,
        GuardId: guard,
        SectionId: section,
        RankId: member.rank,
        Level: member.level,
        Race: member.race,
        Class: member.class,
        Status: status,
        Gender: member.gender,
        ..Default::default()
    }
    .encode()
}

/// The skills the guild learned, and the points it has for more.
pub(super) fn perks(guild: &Guild, rules: &GuildRules) -> io::Result<Vec<u8>> {
    let accounts = guild.accounts();
    S_GUILD_PERK_LIST {
        Guild: guild.name.clone(),
        LeaderName: guild.leader_name().into(),
        GuildId: guild.id,
        LeaderId: guild.leader,
        Level: guild.level,
        Exp: guild.exp,
        NextLevelExp: rules.next_level_exp(guild.level),
        Funds: guild.funds,
        Characters: guild.members.len() as i32,
        Accounts: accounts as i32,
        Size: rules.size(accounts),
        Founded: guild.founded,
        Points: guild.points,
        Perks: guild
            .perks
            .iter()
            .map(|&perk| GuildPerkEntry {
                SkillId: perk,
                Active: rules.perks.get(&perk).is_some_and(|perk| perk.active),
                Replaced: rules.replaced(perk, &guild.perks),
            })
            .collect(),
    }
    .encode()
}

/// One page of the guilds that invited a player; a page past the last one shows the last.
pub(super) fn invitations(guilds: &[Guild], page: i32) -> io::Result<Vec<u8>> {
    let pages = guilds.len().div_ceil(INVITATIONS_PER_PAGE);
    let page = usize::try_from(page).unwrap_or(1).clamp(1, pages.max(1));
    S_REPLY_INVITE_GUILD_LIST {
        Guilds: guilds
            .iter()
            .skip((page - 1) * INVITATIONS_PER_PAGE)
            .take(INVITATIONS_PER_PAGE)
            .map(|guild| GuildInvitationEntry {
                Name: guild.name.clone(),
                GuildId: guild.id,
                Characters: guild.members.len() as i32,
                Introduction: guild.recruiting.introduction.clone(),
                PlayStyle: guild.recruiting.play_style,
                MinLevel: guild.recruiting.min_level,
                MaxLevel: guild.recruiting.max_level,
            })
            .collect(),
        Page: page as i32,
        Pages: pages as i32,
    }
    .encode()
}

pub(super) fn invitation_count(count: usize) -> io::Result<Vec<u8>> {
    S_REQUEST_INVITE_GUILD_TAG {
        Invitations: count as i32,
    }
    .encode()
}

pub(super) fn rank_changed(rank: &GuildRank) -> io::Result<Vec<u8>> {
    S_UPDATE_GUILD_GROUP {
        Name: rank.name.clone(),
        Id: rank.id,
        Authority: rank.authority,
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guild(members: i32) -> Guild {
        Guild {
            id: 7,
            name: "Wolves".into(),
            leader: 1,
            level: 1,
            exp: 0,
            funds: 0,
            announcement: String::new(),
            founded: 5,
            emblem: String::new(),
            recruiting: tera_database::Recruiting::default(),
            perks: Vec::new(),
            points: 1,
            ranks: vec![GuildRank {
                id: 1,
                name: "Master".into(),
                authority: 0,
            }],
            members: (1..=members)
                .map(|id| GuildMember {
                    id,
                    account: format!("account{id}"),
                    name: format!("Hero{id}"),
                    rank: 1,
                    level: 8,
                    race: 0,
                    class: 0,
                    gender: 0,
                    place: [1, 2, 3],
                    last_online: 0,
                    contribution: 0,
                    total_contribution: 0,
                })
                .collect(),
        }
    }

    /// The offsets where the client reads the packets that carry most fields.
    #[test]
    fn packets_have_the_size_and_offsets_the_client_reads() {
        let (guild, rules, guilds) = (guild(2), GuildRules::default(), Guilds::default());
        let number =
            |frame: &[u8], at: usize| i32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
        let offset =
            |frame: &[u8], at: usize| usize::from(u16::from_le_bytes([frame[at], frame[at + 1]]));
        // The variable part starts where the first string or entry does.
        let tail = |frame: &[u8], offsets: &[usize]| {
            let starts = offsets.iter().map(|&at| offset(frame, at));
            starts.filter(|&start| start != 0).min().unwrap()
        };

        let frame = info(&guild, &rules, &guilds, 100, 1, 2).unwrap();
        assert_eq!(tail(&frame, &[6, 8, 10, 12, 14, 16, 18]), 152);
        assert_eq!((number(&frame, 20), number(&frame, 32)), (7, 1));
        assert_eq!((number(&frame, 36), number(&frame, 44)), (5, 1));
        assert_eq!((number(&frame, 93), number(&frame, 97)), (2, 2));
        assert_eq!((number(&frame, 101), number(&frame, 143)), (100, 1));
        assert_eq!((number(&frame, 118), number(&frame, 122)), (-1, -1));
        assert_eq!(number(&frame, 147), 2);

        let page = members(&guild, &rules, &guilds, 0, true).unwrap().remove(0);
        assert_eq!(tail(&page, &[6, 8, 10]), 71);
        assert_eq!((number(&page, 12), number(&page, 48)), (7, 2));
        assert_eq!(page[68..71], [1, 1, 1]);
        let first = offset(&page, 6);
        assert_eq!(
            (number(&page, first + 8), number(&page, first + 32)),
            (1, 1)
        );
        assert_eq!(number(&page, first + 52), OFFLINE);
        assert_eq!(tail(&page, &[first + 4, first + 6]), first + 77);

        let frame = added(&guild.members[0], OFFLINE).unwrap();
        assert_eq!((tail(&frame, &[4]), number(&frame, 6)), (60, 1));
        let frame = crate::guild::member_update(&guild.members[0], OFFLINE).unwrap();
        assert_eq!((tail(&frame, &[4]), number(&frame, 42)), (61, OFFLINE));
        let frame = perks(&guild, &rules).unwrap();
        assert_eq!((tail(&frame, &[8, 10]), number(&frame, 68)), (76, 5));
    }

    #[test]
    fn long_lists_come_in_pages() {
        let (rules, guilds) = (GuildRules::default(), Guilds::default());
        let pages: Vec<_> = members(&guild(63), &rules, &guilds, 0, false)
            .unwrap()
            .iter()
            .map(|page| S_GUILD_MEMBER_LIST::decode(page).unwrap())
            .map(|page| (page.Members.len(), page.FirstPage, page.LastPage))
            .collect();
        assert_eq!(
            pages,
            [(31, true, false), (31, false, false), (1, false, true)]
        );

        let guilds: Vec<_> = (0..9).map(|_| guild(2)).collect();
        for (asked, shown, entries) in [(1, 1, 8), (2, 2, 1), (9, 2, 1), (-3, 1, 8)] {
            let list = invitations(&guilds, asked).unwrap();
            let list = S_REPLY_INVITE_GUILD_LIST::decode(&list).unwrap();
            assert_eq!(
                (list.Page, list.Pages, list.Guilds.len()),
                (shown, 2, entries)
            );
        }
        let none = S_REPLY_INVITE_GUILD_LIST::decode(&invitations(&[], 1).unwrap()).unwrap();
        assert_eq!((none.Page, none.Pages), (1, 0));
    }
}
