// SPDX-License-Identifier: AGPL-3.0-only
//! The party board (LFG): listings that solo players and party leaders post, searches by the
//! poster's level and goal, the listed party's members and applications to join it.
//!
//! A page holds [`PAGE_SIZE`] listings, a goal is at most
//! [`MESSAGE_LIMIT`] characters, a search finds the goals that contain any of its words, and the
//! first page opens with the reader's own listing. Newest first and ignoring case are the
//! emulator's; the sort columns of the search request are not read yet.
//! Joining another party or leaving the world takes a player's listing down.

use std::{collections::HashMap, io, time::Duration};
use tokio::time::Instant;

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, send};
use crate::{handlers::text::plain_line, online::Online, social::system_message};

/// Listings on one page of `S_SHOW_PARTY_MATCH_INFO`.
pub(crate) const PAGE_SIZE: usize = 16;
/// The longest goal a listing keeps, in characters.
pub(crate) const MESSAGE_LIMIT: usize = 60;

/// How long a player waits before announcing a listing again (emulator choice).
const ANNOUNCE_PAUSE: Duration = Duration::from_secs(10);
/// How long an application waits for an answer. The player can ask the same leader again
/// afterwards, also after a no (emulator choice).
const APPLICATION_LASTS: Duration = Duration::from_secs(20);
/// The longest place of a ping that is passed on.
const PLACE_LIMIT: usize = 256;

struct Listing {
    message: String,
    raid: bool,
    /// Posting order; newer listings come first.
    posted: u64,
}

/// The last search a player ran, which later page requests continue.
#[derive(Clone, Default)]
struct Search {
    min_level: i32,
    max_level: i32,
    purpose: String,
}

/// Who shares one pause: a party keeps its number when its leader changes.
#[derive(PartialEq, Eq, Hash)]
enum Announcer {
    Party(u64),
    Alone(i32),
}

#[derive(Default)]
pub(crate) struct Board {
    /// Listings by the player who posted them.
    listings: HashMap<i32, Listing>,
    posted: u64,
    searches: HashMap<i32, Search>,
    /// Open applications: applicant to the leader asked, and until when.
    applications: HashMap<i32, (i32, Instant)>,
    /// When a party, or a player without one, announced a listing last.
    announced: HashMap<Announcer, Instant>,
    /// When an applicant asked a leader last.
    asked: HashMap<(i32, i32), Instant>,
}

impl Board {
    /// Takes `player`'s listing down and forgets their searches and applications.
    pub(super) fn forget(&mut self, player: i32) {
        self.listings.remove(&player);
        self.searches.remove(&player);
        self.applications
            .retain(|&applicant, &mut (owner, _)| applicant != player && owner != player);
    }

    /// Takes down the listing of a player who joined another party.
    pub(super) fn joined(&mut self, player: i32) {
        self.listings.remove(&player);
        self.applications.remove(&player);
    }
}

impl Directory {
    /// Who posted the listing of `player` or of its party. After a change of leader that is not
    /// the leader any more.
    fn poster(&self, player: i32) -> Option<i32> {
        let mut party = self.members(player).iter().map(|member| member.id);
        party
            .find(|id| self.board.listings.contains_key(id))
            .or_else(|| self.board.listings.contains_key(&player).then_some(player))
    }

    /// Who decides about `player`'s party.
    pub(crate) fn leader_of(&self, player: i32) -> i32 {
        let leader = self.members(player).first();
        leader.map_or(player, |leader| leader.id)
    }

    /// `C_REGISTER_PARTY_INFO`: posts or updates `player`'s listing. Party members other than
    /// the leader cannot post.
    pub fn post_listing(
        &mut self,
        player: i32,
        message: &str,
        raid: bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        if self
            .group(player)
            .is_some_and(|id| self.groups[&id][0].id != player)
        {
            return system_message("SMT_PARTYBOARD_CANT_ORDER_YOUR_SOLO", &[]);
        }
        // Everybody on the server may read it.
        let message = plain_line(message);
        if message.is_empty() {
            return system_message("SMT_PARTYBOARD_FAIL_CHANGE_TITLE", &[]);
        }
        if message.chars().count() > MESSAGE_LIMIT {
            return system_message("SMT_PARTYBOARD_FAIL_CHANGE_TITLE_IS_TEXT_LIMIT", &[]);
        }
        // A party has one listing, also one that a former leader posted.
        let former = self.poster(player).filter(|&poster| poster != player);
        let former = former.and_then(|poster| self.board.listings.remove(&poster));
        let board = &mut self.board;
        board.posted += 1;
        let listing = Listing {
            message,
            raid,
            posted: board.posted,
        };
        let former = former.or(board.listings.insert(player, listing));
        let notice = match former {
            None => "SMT_PARTYBOARD_RECORDED_YOUR_LIST",
            Some(_) => "SMT_PARTYBOARD_CHANGE_TITLE",
        };
        let mut frames = system_message(notice, &[])?;
        frames.extend(self.my_listing(player)?);
        Ok(frames)
    }

    /// `C_REQUEST_PARTY_MATCH_LINK`: writes the listing of `player`'s party into everybody's
    /// chat.
    pub fn announce_listing(
        &mut self,
        online: &Online,
        player: i32,
        now: Instant,
    ) -> io::Result<Vec<Vec<u8>>> {
        let leader = self.leader_of(player);
        let listing = self.poster(player);
        let listing = listing.and_then(|poster| self.board.listings.get(&poster));
        let (Some(listing), Some(shown)) = (listing, online.players.get(&leader)) else {
            return system_message("SMT_PARTY_MATCHING_CANT_PR_NO_INFORMATION", &[]);
        };
        let link = S_PARTY_MATCH_LINK {
            Name: shown.name.clone(),
            Message: listing.message.clone(),
            PlayerId: leader as u32,
            Raid: listing.raid,
            Level: shown.level,
            ..Default::default()
        }
        .encode()?;
        let announcer = match self.group(player) {
            Some(party) => Announcer::Party(party),
            None => Announcer::Alone(player),
        };
        let announced = &mut self.board.announced;
        announced.retain(|_, last| now.saturating_duration_since(*last) < ANNOUNCE_PAUSE);
        if announced.contains_key(&announcer) {
            return Ok(Vec::new());
        }
        announced.insert(announcer, now);
        for reader in online.players.values() {
            send(reader, link.clone());
        }
        Ok(Vec::new())
    }

    /// `C_SHARE_USER_PING`: shows the party of `player` a place.
    pub fn share_ping(
        &self,
        online: &Online,
        player: i32,
        ping: C_SHARE_USER_PING,
    ) -> io::Result<()> {
        if ping.Place.chars().count() > PLACE_LIMIT {
            return Ok(());
        }
        let shared = S_SHARE_USER_PING {
            Place: ping.Place,
            PlayerId: player as u32,
            Unk: ping.Unk,
            Kind: ping.Kind,
            ..Default::default()
        }
        .encode()?;
        for member in self.members(player) {
            if let Some(member) = online.players.get(&member.id) {
                send(member, shared.clone());
            }
        }
        Ok(())
    }

    /// `C_UNREGISTER_PARTY_INFO`: takes `player`'s listing down.
    pub fn remove_listing(&mut self, player: i32) -> io::Result<Vec<Vec<u8>>> {
        let poster = if self.leader_of(player) == player {
            self.poster(player)
        } else {
            Some(player)
        };
        if poster
            .and_then(|poster| self.board.listings.remove(&poster))
            .is_none()
        {
            return Ok(Vec::new());
        }
        let applications = &mut self.board.applications;
        applications.retain(|_, (owner, _)| *owner != player);
        let mut frames = system_message("SMT_PARTYBOARD_DELETE_YOUR_LIST", &[])?;
        frames.extend(self.my_listing(player)?);
        Ok(frames)
    }

    /// `S_MY_PARTY_MATCH_INFO`: the listing `player` posted, or their party leader's.
    pub fn my_listing(&self, player: i32) -> io::Result<Vec<Vec<u8>>> {
        let listing = self.poster(player);
        let listing = listing.and_then(|poster| self.board.listings.get(&poster));
        Ok(vec![
            S_MY_PARTY_MATCH_INFO {
                Message: listing.map(|l| l.message.clone()).unwrap_or_default(),
                Registered: u8::from(listing.is_some()),
            }
            .encode()?,
        ])
    }

    /// `C_REQUEST_PARTY_MATCH_INFO`: the first page of listings whose poster's level lies in
    /// `min_level..=max_level` (a zero bound is open) and whose goal contains a
    /// word of `purpose`.
    pub fn search_listings(
        &mut self,
        online: &Online,
        player: i32,
        min_level: i32,
        max_level: i32,
        purpose: &str,
    ) -> io::Result<Vec<Vec<u8>>> {
        let search = Search {
            min_level,
            max_level,
            purpose: purpose.trim().to_lowercase(),
        };
        self.board.searches.insert(player, search);
        self.listing_page(online, player, 0)
    }

    /// `C_REQUEST_PARTY_MATCH_INFO_PAGE`: page `page` (from zero) of `player`'s last search.
    pub fn listing_page(
        &self,
        online: &Online,
        player: i32,
        page: i32,
    ) -> io::Result<Vec<Vec<u8>>> {
        let search = self
            .board
            .searches
            .get(&player)
            .cloned()
            .unwrap_or_default();
        let mut found: Vec<(&i32, &Listing)> = self
            .board
            .listings
            .iter()
            .filter(|(poster, listing)| {
                online.players.get(poster).is_some_and(|poster| {
                    (search.min_level <= 0 || poster.level >= search.min_level)
                        && (search.max_level <= 0 || poster.level <= search.max_level)
                }) && (search.purpose.is_empty() || {
                    let goal = listing.message.to_lowercase();
                    search
                        .purpose
                        .split_whitespace()
                        .any(|word| goal.contains(word))
                })
            })
            .collect();
        let own = self
            .members(player)
            .first()
            .map_or(player, |leader| leader.id);
        found.sort_by_key(|(poster, listing)| (**poster != own, std::cmp::Reverse(listing.posted)));
        let last = found.len().saturating_sub(1) / PAGE_SIZE;
        let page = usize::try_from(page).unwrap_or(0).min(last);
        let listings = found
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .filter_map(|(&poster, listing)| {
                let leader = online.players.get(&poster)?;
                Some(PartyMatchListing {
                    Message: listing.message.clone(),
                    LeaderName: leader.name.clone(),
                    LeaderPlayerId: poster as u32,
                    Raid: listing.raid,
                    PlayerCount: self.members(poster).len().max(1) as u16,
                    ..Default::default()
                })
            })
            .collect();
        Ok(vec![
            S_SHOW_PARTY_MATCH_INFO {
                Listings: listings,
                PageCurrent: page as i16,
                PageCount: last as i16,
            }
            .encode()?,
        ])
    }

    /// `C_PARTY_MATCH_WINDOW_CLOSED`: the board window closed; the search is done.
    pub fn close_board(&mut self, player: i32) {
        self.board.searches.remove(&player);
    }

    /// `C_REQUEST_PARTY_INFO`: the members of `player`'s party, or `player` alone when solo,
    /// for the board's party window.
    pub fn listing_members(&self, online: &Online, player: i32) -> io::Result<Vec<Vec<u8>>> {
        if !online.players.contains_key(&player) {
            return Ok(Vec::new());
        }
        let ids: Vec<i32> = match self.members(player) {
            [] => vec![player],
            members => members.iter().map(|member| member.id).collect(),
        };
        let raid = self
            .board
            .listings
            .get(&ids[0])
            .is_some_and(|listing| listing.raid);
        let members = ids
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let member = online.players.get(id)?;
                Some(PartyInfoMember {
                    Name: member.name.clone(),
                    PlayerId: member.id as u32,
                    Class: member.class as u16,
                    Race: member.race as u16,
                    Gender: member.gender as u16,
                    Level: member.level as u16,
                    Leader: index == 0,
                    ..Default::default()
                })
            })
            .collect();
        Ok(vec![
            S_PARTY_MEMBER_INFO {
                Members: members,
                Raid: raid,
                ..Default::default()
            }
            .encode()?,
        ])
    }

    /// `C_APPLY_PARTY`: `applicant` asks to join the listed party of `member`. Its leader sees
    /// `S_OTHER_USER_APPLY_PARTY` and answers with an invitation or a denial.
    pub fn apply_to_listing(
        &mut self,
        online: &Online,
        applicant: i32,
        member: i32,
        now: Instant,
    ) -> io::Result<Vec<Vec<u8>>> {
        let listing = self.poster(member);
        let listing = listing.and_then(|poster| self.board.listings.get(&poster));
        let Some(raid) = listing.map(|listing| listing.raid) else {
            return system_message("SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_DELETE_LIST", &[]);
        };
        if applicant == member {
            return Ok(Vec::new());
        }
        if self.group(applicant).is_some() {
            return system_message("SMT_PARTY_MATCHING_ALREADY_PARTY", &[]);
        }
        if self
            .group(member)
            .is_some_and(|id| self.members(member).len() >= self.limit(id))
        {
            return system_message("SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_STOP", &[]);
        }
        let leader = self.leader_of(member);
        let asked = &mut self.board.asked;
        asked.retain(|_, last| now.saturating_duration_since(*last) < APPLICATION_LASTS);
        if asked.contains_key(&(applicant, leader)) {
            let name = online
                .players
                .get(&leader)
                .map(|leader| leader.name.as_str());
            let name = [("UserName", name.unwrap_or_default())];
            return system_message("SMT_PARTY_WAITING_UI_MESSAGE", &name);
        }
        let (Some(leader), Some(player)) =
            (online.players.get(&leader), online.players.get(&applicant))
        else {
            return system_message("SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_OFFLINE", &[]);
        };
        let request = S_OTHER_USER_APPLY_PARTY {
            Name: player.name.clone(),
            Raid: raid,
            PlayerId: player.id as u32,
            Class: player.class as u16,
            Race: player.race as u16,
            Gender: player.gender as u16,
            Level: player.level as u16,
            ..Default::default()
        }
        .encode()?;
        if !send(leader, request) {
            return system_message("SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_OFFLINE", &[]);
        }
        self.board.asked.insert((applicant, leader.id), now);
        let lapses = now + APPLICATION_LASTS;
        let applications = &mut self.board.applications;
        applications.insert(applicant, (leader.id, lapses));
        system_message("SMT_PARTYBOARD_APPLY", &[("UserName", &leader.name)])
    }

    /// `C_PARTY_APPLICATION_DENIED`: `leader` turns down `applicant`, who hears of it unless the
    /// application has lapsed.
    pub fn deny_application(
        &mut self,
        online: &Online,
        leader: i32,
        applicant: i32,
        now: Instant,
    ) -> io::Result<()> {
        let applications = &mut self.board.applications;
        applications.retain(|_, (_, lapses)| now < *lapses);
        if applications.get(&applicant).map(|&(asked, _)| asked) != Some(leader) {
            return Ok(());
        }
        applications.remove(&applicant);
        if let (Some(leader), Some(applicant)) =
            (online.players.get(&leader), online.players.get(&applicant))
        {
            for frame in system_message(
                "SMT_PARTYBOARD_CANT_APPLY_OPPONENT_IS_REFUSE",
                &[("UserName", &leader.name)],
            )? {
                send(applicant, frame);
            }
        }
        Ok(())
    }
}
