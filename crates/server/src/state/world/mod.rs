// SPDX-License-Identifier: AGPL-3.0-only
//! Per-session active world visit state: character location, vitals, equipment stats, active
//! abnormalities, dialogs, gathering, merchant contracts, and peer/NPC visibility.

use crate::merchant::Merchant;
use crate::party::Departure;
use crate::{
    combat::CombatState,
    dialog::Dialogs,
    gathering::Gathering,
    npcs::{WorldSpace, broadcast_npc_viewers, broadcast_space_except},
    online::{Player, Players, WorkEvent, game_id},
    party::Parties,
    persistence::{Database, with_database},
    stat_sheet::{Stat, StatSheet},
    state::allowance::Allowance,
    stats::{CombatStats, IncomingStats, Inputs},
    vitals::Vitals,
    work_objects::WorkObjects,
};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
    time::Duration,
};
use tera_assets::CancelCondition;
use tera_database::{Selected, SettingsOwner};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{
    frame, opcode,
    packets::*,
    wire::{Cursor, Packet, Record},
};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::inventory::crystals::{self, Loss, Ward};

mod abnormalities;
mod auras;
mod boosts;
mod flight;
mod jump;
mod kills;
mod movement;
mod noctenium;
mod rest;
pub(crate) mod wings;
pub(crate) use movement::FALL_SPEED;
mod passivities;
mod presence;
pub(crate) use kills::{KillScene, Owner, Taker};
mod progression;
mod settings;
mod stats;
mod switches;
mod way;
pub(crate) use stats::{USER_AT_PEACE, USER_FLYING};
#[cfg(test)]
mod tests;

pub(crate) use flight::Flight;
pub(crate) use noctenium::{Infused, Source};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ItemCooldown {
    Item(u32),
    Group(u32),
}

/// Both initial entry and travel await a topology acknowledgement, but only
/// travel has an existing party membership and live vitals to preserve.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitPhase {
    Selected,
    Present,
    Transferring,
}

pub struct Visit {
    db: Database,
    online: Players,
    parties: Parties,
    state: Selected,
    /// How the costume pieces on head, face and back sit.
    fittings: [StyleTransform; 3],
    pub(crate) catalog: Arc<RuntimeCatalog>,
    stat_inputs: Inputs,
    phase: VisitPhase,
    has_moved: bool,
    /// When the client last reported to be moving, unless it reported a stop since.
    moving_at: Option<Instant>,
    /// How far it can have come.
    way: way::Way,
    /// When a player falling below a floating island is recalled if no report comes first.
    pub fall_recall_at: Option<tokio::time::Instant>,
    /// When a dead player revives on its own.
    revives_at: Option<tokio::time::Instant>,
    /// When and at what height the previous location report was.
    fall_last: Option<(tokio::time::Instant, f32)>,
    /// The highest point of the fall under way.
    falling_from: Option<f32>,
    /// The location report being handled comes from a reaction (knockback, stagger).
    reaction_report: std::sync::atomic::AtomicBool,
    /// Whether movement reports are checked (`ServerConfig::movement_checks`).
    movement_checks: bool,
    mailbox: mpsc::Sender<Vec<u8>>,
    pub inbox: mpsc::Receiver<Vec<u8>>,
    work_mailbox: mpsc::Sender<WorkEvent>,
    pub work_inbox: mpsc::Receiver<WorkEvent>,
    /// Area sections with item rules the player is inside (`item_sections`).
    pub item_sections: Vec<crate::item_sections::ActiveSection>,
    item_cooldowns: HashMap<ItemCooldown, Instant>,
    /// Keeps other sessions from the character until it is saved. The field is dropped after
    /// that.
    pub(crate) seat: Option<crate::seat::Seat>,
    /// Open contracts with NPC services; a map change ends them all.
    pub contracts: Contracts,
    pub gathering: Gathering,
    pub production: crate::gathering::Production,

    pub fishing: crate::fishing::Fishing,
    pub dialogs: Dialogs,
    pub combat: CombatState,
    pub work_objects: WorkObjects,
    pub fallback_usage: Arc<crate::fallbacks::Usage>,
    pub visible_npcs: HashSet<u64>,
    pub(crate) encounter_deadline: Option<tokio::time::Instant>,
    pub mount_id: u32,
    /// The riding skill the mount came with.
    pub(crate) mount_skill: u32,
    pub(crate) flying: wings::Flying,
    /// What it has taken in the air of a mission.
    pub(crate) passing: crate::handlers::guardian::Passing,
    abnormalities: Abnormalities,
    regeneration: passivities::Regeneration,
    pub follower_tick: Option<tokio::time::Instant>,
    /// What the companion that is out does.
    pub(crate) outing: crate::companions::Outing,
    /// The emotes that the costume gives.
    pub(crate) costume_emotes: Vec<u32>,
    /// Items and skills that end.
    pub(crate) lifetimes: crate::inventory::lifetimes::Lifetimes,
    pub(crate) requests: crate::handlers::vanguard::Requests,
    /// The client has been shown the rewards of Guardian Legion missions.
    pub(crate) knows_guardian_rewards: bool,
    /// Adventure coins.
    pub(crate) purse: crate::handlers::coins::Purse,
    /// The experience that waits for a rested character, and how much of it the last kill took.
    pub(crate) rested: tera_database::Rest,
    pub(crate) rest_used: i64,
    pub(crate) dungeon_bonus: crate::dungeons::bonus::Bonus,
    /// The tooltips the client may still ask for: a pointer that runs over a full shop window
    /// asks for many at once.
    pub(crate) tooltips: Allowance,
    /// The questions about a character the client may still ask. A click asks one.
    pub(crate) name_questions: Allowance,
    /// What it may still say in the chat and to single players, and the places it may show to its
    /// party. The others have only so much room for what they are sent.
    pub(crate) lines: Allowance,
    pub(crate) pings: Allowance,
    /// The changes to a raid that the client may still ask for; each tells all of it.
    pub(crate) raid_changes: Allowance,
    /// How often friends may still be told of a new introduction, and of a new state.
    pub(crate) introductions: Allowance,
    pub(crate) states: Allowance,
    /// The lists of a notice board it may still ask for. One can fill a packet.
    pub(crate) board_lists: Allowance,
    /// The prices it may still name to sellers at the broker.
    pub(crate) prices_named: Allowance,
    /// The changes to chat channels it may still make, each of which their members hear of.
    pub(crate) channel_changes: Allowance,
    /// When the player was last told that a service is unavailable.
    pub(crate) notices: crate::handlers::unavailable::Notices,
    /// Since when the character plays.
    since: tokio::time::Instant,
    /// What ends go by, and the only time to send to a client.
    pub(crate) clock: tera_database::Clock,
    /// The skills the character may start, once its skill list went out.
    pub(crate) startable: Option<crate::quests::skills::Startable>,
    /// Quest state that lives only for the session: escorts, defences, hidden trackers and
    /// the cached journal.
    pub quest: QuestSession,
    /// The day whose present for logins the client knows of.
    pub(crate) login_day: i64,
    /// The day the client knows has begun.
    pub(crate) login_told: i64,
    /// The last topology load was the one after choosing the character.
    pub(crate) first_entry: bool,
    /// The last topology load ended a travel rather than the first entry or a revival within
    /// the continent.
    pub arrived_by_travel: bool,
    /// The topology being loaded belongs to a revival within the continent.
    pub(crate) reviving_here: bool,
    /// A teleport offer waiting for `C_REPLY_TELEPORT`.
    pub teleport_offer: Option<crate::teleports::TeleportOffer>,
    pub(crate) flight: Option<Flight>,
    /// The jump off a jump gear the player is in.
    jump: Option<jump::Jump>,
    noctenium: noctenium::Noctenium,
    /// The campfire the player rests at.
    rest: Option<rest::Rest>,
    /// It has heard that its group fights, which keeps it from resting.
    kept_from_fire: bool,
    /// The player got off a Pegasus and has not moved since.
    landed: bool,
    /// GM protection against incoming damage, kept across zone changes.
    damage_guard: crate::online::DamageGuard,
    /// The character reached a level that brings its guild experience.
    guild_exp: bool,
    /// Set from outside when the skills of its guild are others now.
    perks_changed: Arc<std::sync::atomic::AtomicBool>,
    /// Achievement events waiting for the session to count them after the current request.
    pub achievement_events: Vec<crate::achievements::Event>,
    /// Members of the last party roster this player received; 0 outside a party.
    pub party_size: usize,
    /// The player has just left a party; nobody stays in the dungeon of a party it is not in.
    pub(crate) left_party: bool,
    /// Kills toward the clear of the dungeon this run is in.
    pub dungeon_run: crate::dungeons::DungeonRun,
    /// The tasks it has chosen for an Ace dungeon.
    pub(crate) ace: Option<crate::ace::AceRun>,
    /// When the dead character is offered the retry of its dungeon again.
    pub(crate) retry_again: Option<Instant>,
    /// What follows from the character's death has been done. Nobody logs in dead: whoever left
    /// without HP comes back with all of it.
    death_settled: bool,
    /// The character died of a fall, which breaks no crystals.
    fell: bool,
    /// How the visit ends.
    departure: Departure,
    /// `close` already saved the character; `Drop` has nothing left to do.
    closed: bool,
}

/// The creature template of a player: `10000 + (race * 2 + gender + 1) * 100 + class + 1`.
pub fn player_template_id(race: i32, gender: i32, class: i32) -> u32 {
    (10_000 + (i64::from(race) * 2 + i64::from(gender) + 1) * 100 + i64::from(class) + 1) as u32
}

/// What passivities make of an abnormality on the character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Potency {
    /// Multiplier of its stat changes and of what it does to HP and MP over time (162, 228).
    pub strength: f64,
    /// Multiplier of the HP it gives over time (110, 165).
    pub healing: f64,
    /// What the healer who gave it makes of the points it heals each time.
    pub healer: f64,
}

impl Default for Potency {
    fn default() -> Self {
        Self {
            strength: 1.0,
            healing: 1.0,
            healer: 1.0,
        }
    }
}

/// The running abnormalities of the character.
#[derive(Default)]
pub(super) struct Abnormalities {
    /// Expiry of each running abnormality.
    pub(super) active: HashMap<u32, tokio::time::Instant>,
    /// Stacks of the running abnormalities; each stack applies the stat effects once more.
    pub(super) levels: HashMap<u32, u32>,
    /// What they draw from the stats of their casters.
    pub(super) links: crate::stat_sheet::StatLinks,
    /// What passivities make of a running abnormality, where they change it.
    pub(super) potency: HashMap<u32, Potency>,
    /// Next due time of each periodic HP/MP effect, keyed by abnormality and effect index.
    pub(super) ticks: HashMap<(u32, usize), tokio::time::Instant>,
    /// What ended abnormalities leave behind, started once the current change is complete.
    follow_ups: Vec<tera_datacenter::FollowUp>,
    /// Abnormalities a finished skill ends a second later.
    ending: Vec<(tokio::time::Instant, u32)>,
    /// Abnormalities of scripted territories the character stands in.
    territorial: HashSet<u32>,
    /// The newest abnormality that changes MP costs (effect 230); older ones do nothing, and
    /// the end of any of them clears it.
    pub(super) mp_cost: Option<u32>,
    /// What an abnormality promised to offer when the character dies (effect 229). A second one
    /// adds nothing, and the end of any of them takes it back, unless it is death itself.
    promise: Option<tera_assets::Resurrection>,
    auras: Vec<auras::HeldAura>,
    givers: auras::Givers,
}

/// Contracts the character holds with NPC services.
#[derive(Default)]
pub struct Contracts {
    pub(crate) warehouse: Option<i32>,
    pub(crate) enchant: Option<crate::enchanting::ItemContract>,
    pub(crate) repair: Option<crate::enchanting::ItemContract>,
    pub(crate) binding: Option<crate::handlers::binding::Binding>,
    pub(crate) options: Option<crate::handlers::options::OptionContract>,
    pub(crate) evolution: Option<i32>,
    pub(crate) dismantling: Option<crate::handlers::dismantling::Dismantling>,
    /// More slots or one more extra pocket, as kind and number.
    pub(crate) expansion: Option<(i32, i32)>,
    pub(crate) raising: Option<crate::companions::raising::Raising>,
    pub(crate) boxes: Option<crate::handlers::boxes::BoxWindow>,
    /// Contract type and ID.
    pub(crate) polishing: Option<(i32, i32)>,
    pub(crate) ep: Option<i32>,
    pub(crate) ep_reset: Option<crate::handlers::ep::EpReset>,
    pub(crate) fusion: Option<crate::handlers::cards::fusion::FusionWindow>,
    pub(crate) gear: Option<crate::handlers::gear::GearContract>,
    pub(crate) cube: Option<crate::handlers::cubes::CubeWindow>,
    /// The contract of an enchantment scroll whose bar runs.
    pub(crate) scroll: Option<i32>,
    pub(crate) parcel: Option<crate::handlers::mail::Draft>,
    pub(crate) travel: Option<crate::handlers::travel::TravelContract>,
    /// The Pegasus menu whose map the client is opening, and where it was chosen.
    pub(crate) pegasus_map: Option<(i32, [f32; 3])>,
    pub ingame_store: Option<i32>,
    /// The client may leave the dressing room without a word, so it never counts as taken.
    pub(crate) dressing_room: Option<i32>,
    pub merchant: Option<Merchant>,
    pub(crate) currency_shop: Option<crate::handlers::currency_shop::OpenShop>,
    pub(crate) broker: Option<crate::handlers::broker::Window>,
    /// The notice board the player looks at, and where it stood when it opened it.
    pub(crate) board: Option<(i32, (i32, [f32; 3]))>,
    pub(crate) training: Option<crate::handlers::training::Window>,
    /// When the player last looked through offers. It outlives the window.
    pub(crate) broker_asked: Option<tokio::time::Instant>,
    pub(crate) pending_recipe: Option<crate::consumables::PendingRecipe>,
    pub(crate) crafting: Option<crate::handlers::crafting::Crafting>,
    /// The voucher for which the player chooses a new name.
    pub(crate) new_name: Option<crate::handlers::looks::Offer>,
    pub(crate) dyeing: Option<crate::handlers::looks::dyes::Window>,
    pub(crate) coupon: Option<crate::handlers::looks::coupons::Window>,
    pub(crate) fitting: Option<i32>,
    /// A new appearance, once the countdown is over.
    pub(crate) makeover: Option<crate::handlers::looks::makeover::Waiting>,
}

/// A stack as contracts name it: one instance, or copies of an item from any of its stacks
/// (instance 0), as mail attaches them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StackRef {
    instance: i64,
    item: u32,
}

impl StackRef {
    pub(crate) fn new(instance: i64, item: u32) -> Self {
        Self { instance, item }
    }

    /// Whether both could take from the same stack.
    pub(crate) fn overlaps(self, other: Self) -> bool {
        if self.instance == 0 || other.instance == 0 {
            self.item == other.item
        } else {
            self.instance == other.instance
        }
    }
}

impl Contracts {
    /// Whether the player's one contract is taken. A running recipe is not a contract.
    pub(crate) fn any_open(&self) -> bool {
        self.warehouse.is_some()
            || self.enchant.is_some()
            || self.repair.is_some()
            || self.binding.is_some()
            || self.options.is_some()
            || self.evolution.is_some()
            || self.dismantling.is_some()
            || self.expansion.is_some()
            || self.raising.is_some()
            || self.boxes.is_some()
            || self.polishing.is_some()
            || self.ep.is_some()
            || self.ep_reset.is_some()
            || self.fusion.is_some()
            || self.gear.is_some()
            || self.cube.is_some()
            || self.scroll.is_some()
            || self.parcel.is_some()
            || self.travel.is_some()
            || self.ingame_store.is_some()
            || self.merchant.is_some()
            || self.currency_shop.is_some()
            || self.broker.is_some()
            || self.crafting.is_some()
    }

    /// Whether an open contract already uses this stack.
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        self.attached(stack) || self.works_on(stack)
    }

    /// Whether the mail being written has this stack attached.
    pub(crate) fn attached(&self, stack: StackRef) -> bool {
        self.parcel.as_ref().is_some_and(|draft| draft.holds(stack))
    }

    /// Whether an open contract other than the mailbox uses this stack.
    pub(crate) fn works_on(&self, stack: StackRef) -> bool {
        [self.enchant, self.repair]
            .into_iter()
            .flatten()
            .filter_map(|contract| contract.item)
            .any(|(id, item)| stack.overlaps(StackRef::new(id as i64, item)))
            || self.binding.is_some_and(|open| open.holds(stack))
            || self.options.is_some_and(|open| open.holds(stack))
            || self.boxes.is_some_and(|window| window.takes(stack))
            || self.ep_reset.is_some_and(|open| open.holds(stack))
            || self.raising.as_ref().is_some_and(|open| open.lists(stack))
            || (self.fusion.as_ref()).is_some_and(|open| open.holds(stack))
            || self.gear.is_some_and(|open| open.holds(stack))
            || self.cube.as_ref().is_some_and(|open| open.holds(stack))
            || self
                .dismantling
                .as_ref()
                .is_some_and(|contract| contract.lists(stack))
            || self
                .merchant
                .as_ref()
                .is_some_and(|merchant| merchant.sells(stack))
    }

    /// Ends every contract (map changes, leaving the NPC).
    pub fn clear(&mut self) {
        *self = Self {
            broker_asked: self.broker_asked,
            ..Default::default()
        };
    }
}

/// Quest state kept for the session only.
pub struct QuestSession {
    /// The escort task the player is running (`호위Task`).
    pub escort: Option<crate::quests::escort::Escort>,
    /// The defence task the player is running (`수호Task`).
    pub defence: Option<crate::quests::escort::Defence>,
    /// The time limits of the player's other tasks.
    pub timed: Vec<crate::quests::timed::TimedTask>,
    /// Quests the player hid from the tracker.
    pub hidden_tracked: HashSet<i32>,
    /// Quests the player abandoned since the login.
    pub(crate) abandoned: HashSet<i32>,
    /// Every quest the character ever abandoned.
    pub(crate) given_up: std::collections::HashMap<i32, tera_database::GivenUp>,
    /// The player has read that quests wait for room in the journal.
    pub(crate) told_of_full_journal: bool,
    /// The level or the gear changed, so other quests may be open now.
    pub(crate) conditions_changed: bool,
    /// The last quest journal read, reused until the store's journal version changes.
    pub(crate) journal: crate::quests::JournalCache,
}

/// What a leaving character saves, taken from the visit so the write can run off the
/// async workers.
struct Farewell {
    id: i32,
    phase: VisitPhase,
    departing: bool,
    zone: i32,
    xyz: [f32; 3],
    heading: i16,
    hp: i64,
    mp: i32,
    /// `None` when the character never entered the world.
    abnormalities: Option<Vec<tera_database::SavedAbnormality>>,
    /// Party gold the session had not received yet.
    gold: u32,
    /// Skill polishing experience of the party, the same way.
    polishing_exp: i64,
    /// Party drops the session had not received yet; they go back on the ground.
    drops: Vec<crate::npcs::LootDrop>,
    /// Passivities that rest, saved along with the abnormalities.
    resting: Vec<(i32, i64)>,
    /// Skills that cool down, the same way.
    cooldowns: Vec<(u32, i64)>,
    seconds_played: i64,
}

impl Farewell {
    /// Breaks a crystal, or takes the stack that saves it from the abnormalities to save.
    fn lose_crystal(
        &mut self,
        store: &mut tera_database::Store,
        catalog: &RuntimeCatalog,
        ward: Ward,
    ) {
        match crystals::lose_on_death(store, catalog, self.id, ward) {
            Ok(Loss::Warded(id)) => {
                let saved = self.abnormalities.iter_mut().flatten();
                for abnormality in saved.filter(|saved| saved.id == id) {
                    abnormality.stacks = abnormality.stacks.saturating_sub(1);
                }
                if let Some(saved) = &mut self.abnormalities {
                    saved.retain(|saved| saved.id != id || saved.stacks > 0);
                }
            }
            Ok(Loss::Broken(_) | Loss::Nothing) => {}
            Err(error) => tracing::error!("Failed to break a crystal at logout: {error}"),
        }
    }

    fn save(&self, db: &mut tera_database::Store) {
        if self.phase != VisitPhase::Selected {
            crate::gathering::on_logout(db, self.id);
            if let Err(error) = db.account_leaves(self.id) {
                tracing::error!("Failed to save when an account left: {error}");
            }
            if let Err(error) = db.add_play_time(self.id, self.seconds_played) {
                tracing::error!("Failed to save the time played: {error}");
            }
        }
        if self.gold > 0 {
            let gold = crate::npcs::GOLD_ITEM_ID;
            if let Err(e) = db.grant_loot(self.id, gold, self.gold, gold) {
                tracing::error!("Failed to pay out shared gold: {e}");
            }
        }
        if self.polishing_exp > 0
            && let Err(e) = db.add_polishing_exp(self.id, self.polishing_exp)
        {
            tracing::error!("Failed to pay out shared skill polishing experience: {e}");
        }
        // Travel has already committed the destination. During a departure
        // script the visible coordinates still describe the previous map.
        let saved = match self.phase {
            VisitPhase::Selected => Ok(()),
            VisitPhase::Present if !self.departing => {
                db.save_world_state(self.id, self.zone, self.xyz, self.heading, self.hp, self.mp)
            }
            VisitPhase::Present | VisitPhase::Transferring => {
                db.save_vitals(self.id, self.hp, self.mp)
            }
        };
        let saved = saved.and_then(|()| match &self.abnormalities {
            Some(abnormalities) => db
                .save_abnormalities(self.id, abnormalities)
                .and_then(|()| db.save_passivity_cooldowns(self.id, &self.resting))
                .and_then(|()| db.save_skill_cooldowns(self.id, &self.cooldowns)),
            None => Ok(()),
        });
        if let Err(e) = saved {
            tracing::error!("Failed to persist character state: {e}");
        }
        db.release(self.id);
    }
}

impl Visit {
    /// Leaves the world and saves the character on a blocking thread. Sessions end their
    /// visit this way; `Drop` only covers a visit dropped without it (tests, panics).
    /// Returns the party drops that no longer reached the session.
    pub async fn close(mut self, departure: Departure) -> Vec<crate::npcs::LootDrop> {
        self.departure = departure;
        let ward = self.crystal_ward();
        self.closed = true;
        let mut farewell = self.leave();
        let drops = std::mem::take(&mut farewell.drops);
        // Whoever leaves in the moment of death pays for it all the same.
        let dying =
            farewell.phase == VisitPhase::Present && farewell.hp <= 0 && !self.death_settled;
        let (db, catalog) = (self.db.clone(), self.catalog.clone());
        let saved = with_database(db, move |store| {
            if dying {
                farewell.lose_crystal(store, &catalog, ward);
            }
            farewell.save(store);
            Ok(())
        })
        .await;
        if let Err(e) = saved {
            tracing::error!("Failed to persist character state: {e}");
        }
        drops
    }

    /// Takes the character out of presence and parties and returns what to save.
    fn leave(&mut self) -> Farewell {
        let id = self.state.character.Id;
        crate::gathering::let_go(self);
        let marks = crate::combat::close_chains(&self.catalog.clone(), self);
        let mut abnormalities = (self.phase != VisitPhase::Selected).then(|| {
            let mut saved = self.abnormalities_to_save();
            saved.retain(|saved| !marks.contains(&saved.id));
            saved
        });
        if self.phase != VisitPhase::Selected {
            self.inbox.close();
            if self.entered() {
                let max_hp = self.vitals().max_hp;
                self.unpublish();
                self.state.character.Hp = self.hp_after_fall(self.state.character.Hp, max_hp);
            }
            self.parties.lock().leave_world(id, self.departure);
        } else {
            self.parties.lock().stays_away(id, self.departure);
        }
        {
            let mut online = self.online.lock();
            online.instances.remove(&id);
            if let Err(error) = online.lose_battleground_player(id, tokio::time::Instant::now()) {
                tracing::warn!("Could not take a player out of a battleground: {error}");
            }
        }
        // A killing hit may not have reached this session yet.
        if self.state.character.Hp <= 0
            && let Some(saved) = &mut abnormalities
        {
            saved.retain(|saved| self.catalog.abnormality_stats(saved.id).kept_on_death);
        }
        // Who leaves in flight or in a jump is saved at its landing, and who soars on a mount
        // below it.
        let (zone, xyz, heading) = self.flight.map_or(
            (self.state.zone, self.ground_place(), self.state.heading),
            |flight| flight.landing,
        );
        self.online.lock().chat_logout(id);
        if let Err(error) = self.online.lock().guild_logout(&self.state.character) {
            tracing::warn!("Could not tell a guild of a logout: {error}");
        }
        // What the party gives from now on finds a closed mailbox and stays on the ground.
        self.work_inbox.close();
        let (mut gold, mut polishing_exp, mut drops) = (0_u32, 0_i64, Vec::new());
        while let Ok(event) = self.work_inbox.try_recv() {
            match event {
                WorkEvent::GoldShare(amount) => gold = gold.saturating_add(amount),
                WorkEvent::PolishingExp(exp) => polishing_exp = polishing_exp.saturating_add(exp),
                WorkEvent::Loot(drop) => drops.push(*drop),
                _ => {}
            }
        }
        let gold = crate::combat::loot::own_gold(self, gold);
        let effect = tera_assets::effects::AbnormalityEffectType::PolishingExp;
        let polishing_exp = self.boosted(polishing_exp, effect);
        Farewell {
            id,
            phase: self.phase,
            departing: self.work_objects.departing(),
            zone,
            xyz,
            heading,
            hp: self.state.character.Hp,
            mp: self.state.character.Mp,
            abnormalities,
            gold,
            polishing_exp,
            drops,
            resting: self.combat.resting_passivities(),
            cooldowns: self.combat.running_cooldowns(),
            seconds_played: self.seconds_played(),
        }
    }

    /// How long this visit has lasted.
    pub(crate) fn seconds_played(&self) -> i64 {
        i64::try_from(self.since.elapsed().as_secs()).unwrap_or(i64::MAX)
    }
}

impl Visit {
    /// Whether the party rolls for a drop of the kind `item`.
    pub(crate) fn party_rolls_for(&self, item: u32) -> bool {
        self.parties.lock().rolls_for(self.state.character.Id, item)
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        let farewell = self.leave();
        farewell.save(&mut self.db.lock());
    }
}

fn prepare_character(
    store: &mut tera_database::Store,
    catalog: &RuntimeCatalog,
    account: &str,
    selected: &mut Selected,
    keeps_copy: bool,
) -> io::Result<(Inputs, HashSet<i32>, Vec<u32>)> {
    let id = selected.character.Id;
    let class = selected.character.Class;
    // Its party's dungeon is gone: whoever comes back stands where it went in from.
    if !keeps_copy {
        let back = store.leave_dungeon(id, selected.zone, None);
        if let Some((zone, xyz, heading)) = back.map_err(io::Error::other)? {
            (selected.zone, selected.xyz, selected.heading) = (zone, xyz, heading);
        }
    }
    let (ended, undressed) = crate::inventory::lifetimes::end_before_entry(store, catalog, id)?;
    store
        .ensure_starter_items(id, class)
        .map_err(io::Error::other)?;
    let naked = selected.character.Equipment == [0; 48];
    if naked {
        store
            .ensure_starter_equipment(id, class)
            .map_err(io::Error::other)?;
    }
    if naked || undressed {
        selected.character = store
            .list(account)
            .map_err(io::Error::other)?
            .into_iter()
            .find(|c| c.Id == id)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "selected character disappeared")
            })?;
    }
    let corrected = store.correct_worn_slots(id, |template| catalog.items.slot(template));
    // An item in the wrong slot is no reason to keep the player out.
    if let Err(error) = corrected {
        tracing::warn!(character = id, %error, "Belts and brooches keep their old slots");
    }
    let hidden = store.hidden_tracked_quests(id).map_err(io::Error::other)?;
    Ok((Inputs::load(store, catalog, id)?, hidden, ended))
}

impl Visit {
    pub async fn select(
        db: Database,
        online: Players,
        parties: Parties,
        fallback_usage: Arc<crate::fallbacks::Usage>,
        catalog: Arc<RuntimeCatalog>,
        account: String,
        packet: &[u8],
    ) -> io::Result<Option<Self>> {
        let id = i32::read(packet, &mut Cursor::at(packet, 4))?;
        let place = parties.clone();
        with_database(db.clone(), move |store| {
            let Some(mut state) = store.select(&account, id).map_err(io::Error::other)? else {
                return Ok(None);
            };
            // A place in a party is kept, and so is the party's copy of a dungeon.
            let copy = parties.lock().returns(id, state.zone);
            let copy = copy.or_else(|| online.lock().battlegrounds.copy_for(id, state.zone));
            // Until Visit exists there is no Drop handler to release the reservation.
            let (stat_inputs, hidden_tracked_quests, ended) =
                prepare_character(store, &catalog, &account, &mut state, copy.is_some())
                    .inspect_err(|_| store.release(id))?;
            let abnormalities = store
                .abnormalities(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let resting = store
                .passivity_cooldowns(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let given_up = store
                .abandoned_quests(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let cooldowns = store
                .skill_cooldowns(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let rested = store
                .begin_after_rest(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let coins = store
                .coins(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let worn = store
                .items(id, tera_database::Container::Equipment)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let fittings = [14, 15, 18].map(|slot| {
                let piece = worn.iter().find(|item| item.position.slot == slot);
                let fitting = piece.and_then(|item| item.state.fitting);
                crate::handlers::looks::fitting::transform(fitting)
            });
            // A raid tells whoever joins it two things about each of its 30 members.
            let (mailbox, inbox) = mpsc::channel(128);
            let (work_mailbox, work_inbox) = mpsc::channel(64);
            let tag = store
                .guild_tag(id)
                .inspect_err(|_| store.release(id))
                .map_err(io::Error::other)?;
            let perks_changed = {
                let mut online = online.lock();
                let perks_changed = online.guilds.admit(id, tag, mailbox.clone());
                if let Some(copy) = copy {
                    online.instances.insert(id, (state.zone, copy));
                }
                perks_changed
            };
            let mut visit = Self {
                guild_exp: false,
                perks_changed,
                death_settled: false,
                fell: false,
                db,
                online,
                parties,
                state,
                fittings,
                catalog,
                stat_inputs,
                phase: VisitPhase::Selected,
                has_moved: false,
                moving_at: None,
                way: Default::default(),
                reaction_report: Default::default(),
                fall_recall_at: None,
                revives_at: None,
                fall_last: None,
                falling_from: None,
                movement_checks: true,
                mailbox,
                inbox,
                work_mailbox,
                work_inbox,
                item_sections: Vec::new(),
                item_cooldowns: HashMap::new(),
                seat: None,
                contracts: Contracts::default(),
                gathering: Gathering::default(),
                production: Default::default(),

                fishing: Default::default(),
                dialogs: Dialogs::default(),
                combat: CombatState::default(),
                work_objects: WorkObjects::default(),
                fallback_usage,
                visible_npcs: HashSet::new(),
                encounter_deadline: None,
                mount_id: 0,
                mount_skill: 0,
                flying: Default::default(),
                passing: Default::default(),
                abnormalities: Abnormalities::default(),
                regeneration: Default::default(),
                follower_tick: None,
                outing: Default::default(),
                costume_emotes: Vec::new(),
                lifetimes: crate::inventory::lifetimes::Lifetimes::new(ended),
                requests: Default::default(),
                knows_guardian_rewards: false,
                purse: crate::handlers::coins::Purse::new(coins),
                rested,
                rest_used: 0,
                dungeon_bonus: Default::default(),
                tooltips: Allowance::new(60.0, 20.0),
                name_questions: Allowance::new(10.0, 1.0),
                lines: Allowance::new(20.0, 2.0),
                pings: Allowance::new(5.0, 1.0),
                raid_changes: Allowance::new(10.0, 2.0),
                introductions: Allowance::new(3.0, 0.1),
                states: Allowance::new(5.0, 0.2),
                board_lists: Allowance::new(5.0, 0.5),
                prices_named: Allowance::new(5.0, 0.1),
                channel_changes: Allowance::new(10.0, 0.5),
                notices: Default::default(),
                since: tokio::time::Instant::now(),
                clock: store.clock(),
                startable: None,
                quest: QuestSession {
                    escort: None,
                    defence: None,
                    timed: Vec::new(),
                    hidden_tracked: hidden_tracked_quests,
                    abandoned: HashSet::new(),
                    given_up,
                    told_of_full_journal: false,
                    conditions_changed: false,
                    journal: crate::quests::JournalCache::new(store.journal_version()),
                },
                teleport_offer: None,
                flight: None,
                jump: None,
                noctenium: Default::default(),
                rest: None,
                kept_from_fire: false,
                landed: false,
                login_day: 0,
                login_told: 0,
                first_entry: false,
                arrived_by_travel: false,
                reviving_here: false,
                damage_guard: Default::default(),
                achievement_events: Vec::new(),
                party_size: 0,
                left_party: false,
                dungeon_run: Default::default(),
                ace: None,
                retry_again: None,
                departure: Departure::Lost,
                closed: false,
            };
            visit.restore_abnormalities(abnormalities);
            visit.combat.rest_passivities(&resting);
            visit.combat.restore_cooldowns(&cooldowns);
            Ok(Some(visit))
        })
        .await
        .inspect_err(|_| place.lock().stays_away(id, Departure::Lost))
    }

    fn publish(&self) -> io::Result<()> {
        let [x, y, z] = self.state.xyz;
        let (max_hp, max_mp) = self.max_vitals();
        let mut online = self.online.lock();
        let character = &self.state.character;
        let vitals = Vitals::within(character.Hp, character.Mp, max_hp, max_mp);
        let equipment = |index: usize| {
            u32::from_le_bytes(
                character.Equipment[index * 4..index * 4 + 4]
                    .try_into()
                    .unwrap(),
            )
        };
        let style = |index: usize| {
            u32::from_le_bytes(
                character.Styles[index * 4..index * 4 + 4]
                    .try_into()
                    .unwrap(),
            )
        };
        let dye = |index: usize| {
            u32::from_le_bytes(character.Dyes[index * 4..index * 4 + 4].try_into().unwrap())
        };
        let (guild_name, guild_rank, guild_logo) = online
            .guilds
            .tag(character.Id)
            .map(|tag| (tag.name.clone(), tag.rank.clone(), tag.emblem.clone()))
            .unwrap_or_default();
        let avatar = S_SPAWN_USER {
            Name: character.Name.clone(),
            GuildName: guild_name,
            GuildRank: guild_rank,
            GuildLogo: guild_logo,
            Details: character.Details.clone(),
            Shape: character.Shape.clone(),
            PlayerId: character.Id as u32,
            GameId: self.game_id(),
            TemplateId: self.template_id(),
            WalkSpeed: 50,
            RunSpeed: 150,
            Appearance: character.Appearance,
            Appearance2: character.Appearance2,
            Weapon: equipment(0),
            Body: equipment(3),
            Hand: equipment(4),
            Feet: equipment(5),
            Underwear: equipment(9),
            Head: equipment(10),
            Face: equipment(11),
            StyleHead: style(0),
            StyleFace: style(1),
            StyleBack: style(2),
            StyleWeapon: style(3),
            StyleBody: style(4),
            StyleFootprint: style(5),
            WeaponEnchant: character.WeaponEnchant,
            WeaponDye: dye(0),
            BodyDye: dye(3),
            HandDye: dye(4),
            FeetDye: dye(5),
            UnderwearDye: dye(9),
            StyleBackDye: dye(10),
            StyleHeadDye: dye(11),
            StyleFaceDye: dye(12),
            StyleBodyDye: character.CostumeDye,
            StyleHeadTransform: self.fittings[0].clone(),
            StyleFaceTransform: self.fittings[1].clone(),
            StyleBackTransform: self.fittings[2].clone(),
            UsedStyleHeadTransform: self.fittings[0] != StyleTransform::default(),
            Level: character.Level,
            ..Default::default()
        };
        let instance = online.instances.get(&character.Id).map(|&(_, copy)| copy);
        let side = online.battlegrounds.side(character.Id, self.state.zone);
        online.players.insert(
            character.Id,
            Player {
                id: character.Id,
                name: character.Name.clone(),
                zone: self.state.zone,
                instance,
                level: character.Level,
                x,
                y,
                z,
                class: character.Class,
                race: character.Race,
                gender: character.Gender,
                hp: vitals.hp,
                mp: vitals.mp,
                max_hp: vitals.max_hp,
                max_mp: vitals.max_mp,
                mana: Default::default(),
                incoming_stats: self.incoming_stats(),
                abnormalities: self.abnormalities.active.clone(),
                mailbox: self.mailbox.clone(),
                work_mailbox: self.work_mailbox.clone(),
                avatar: Arc::new(avatar),
                heading: self.state.heading,
                displayed: Default::default(),
                followers: Vec::new(),
                displayed_followers: Default::default(),
                pending_despawns: Vec::new(),
                visible_npcs: Default::default(),
                shield: 0,
                great_shield: 0,
                owed_damage: 0,
                barrier: Default::default(),
                abnormality_damage: Default::default(),
                damage_guard: self.damage_guard,
                flying: self.flying(),
                soaring: None,
                unseated: false,
                reaction: None,
                reaction_gauge: Default::default(),
                action: None,
                skill_hit_invincibility: None,
                block: Default::default(),
                block_toll: Default::default(),
                in_combat: self.combat.in_combat(),
                pve_damaged_at: None,
                rivals_until: None,
                pve_cleared_at: None,
                resurrection: None,
                getting_up: false,
                mission: None,
                recent_skills: Default::default(),
                combo: Default::default(),
                feats: None,
                killer: None,
                duel: None,
                side,
            },
        );
        online.reconcile(character.Id, false)
    }

    /// The online players, for requests about another player.
    pub(crate) fn online(&self) -> &Players {
        &self.online
    }

    #[cfg(test)]
    pub(crate) fn parties(&self) -> &Parties {
        &self.parties
    }

    pub fn game_id(&self) -> u64 {
        game_id(self.state.character.Id)
    }

    /// Publishes a started skill for the NPC AI's skill category selectors.
    pub(crate) fn record_skill(&self, categories: &[i32], duration: Duration) {
        if let Some(player) = self.online.lock().players.get_mut(&self.state.character.Id) {
            player.record_skill(categories.to_vec(), duration);
        }
    }

    /// When an NPC last damaged this player, and with `clear` forgets it.
    pub(crate) fn take_pve_damaged_at(&self, clear: bool) -> Option<Instant> {
        let mut online = self.online.lock();
        let player = online.players.get_mut(&self.state.character.Id)?;
        if clear {
            player.pve_cleared_at = Some(Instant::now());
            player.pve_damaged_at.take()
        } else {
            player.pve_damaged_at
        }
    }

    /// Whether a blow from or against another player still keeps the combat stance. Forgets one
    /// that does not, or that `clear` ends.
    pub(crate) fn fights_rivals(&self, clear: bool) -> bool {
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&self.state.character.Id) else {
            return false;
        };
        let until = player.rivals_until;
        let fights = !clear && player.hp > 0 && until.is_some_and(|until| Instant::now() < until);
        if !fights {
            player.rivals_until = None;
        }
        fights
    }

    /// Shares this player's latest PvE damage time with party members in the same zone.
    /// A member whose stance ended after that damage keeps its peace; a member at peace is
    /// woken to start its stance.
    pub(crate) fn share_pve_damage(&self) {
        let id = self.state.character.Id;
        let members: Vec<i32> = self
            .parties
            .lock()
            .members(id)
            .iter()
            .map(|member| member.id)
            .filter(|&member| member != id)
            .collect();
        if members.is_empty() {
            return;
        }
        let mut online = self.online.lock();
        let Some((taken, place)) = online
            .players
            .get(&id)
            .and_then(|player| Some((player.pve_damaged_at?, (player.zone, player.instance))))
        else {
            return;
        };
        for member in members {
            let Some(player) = online.players.get_mut(&member) else {
                continue;
            };
            if (player.zone, player.instance) != place
                || player.hp <= 0
                || player
                    .pve_cleared_at
                    .is_some_and(|cleared| cleared >= taken)
                || player.pve_damaged_at.is_some_and(|known| known >= taken)
            {
                continue;
            }
            let wake = player.pve_damaged_at.is_none();
            player.pve_damaged_at = Some(taken);
            if wake {
                let _ = player.work_mailbox.try_send(WorkEvent::PveDamaged);
            }
        }
    }

    pub fn character(&self) -> &LobbyEntry {
        &self.state.character
    }

    pub fn location(&self) -> (i32, [f32; 3]) {
        (self.state.zone, self.state.xyz)
    }

    /// Puts a player whose world has not loaded yet somewhere else.
    pub(crate) fn begin_at(&mut self, zone: i32, xyz: [f32; 3], heading: i16) {
        self.state.zone = zone;
        self.state.xyz = xyz;
        self.state.heading = heading;
    }

    pub fn heading(&self) -> i16 {
        self.state.heading
    }

    pub(crate) fn item_ready(&self, item: ItemCooldown) -> bool {
        self.item_cooldowns
            .get(&item)
            .is_none_or(|&until| Instant::now() >= until)
    }

    /// For tests that move their own clock.
    #[cfg(test)]
    pub(crate) fn forget_item_cooldowns(&mut self) {
        self.item_cooldowns.clear();
    }

    pub(crate) fn start_item_cooldown(&mut self, item: ItemCooldown, duration: Duration) {
        self.item_cooldowns.insert(item, Instant::now() + duration);
    }

    /// What the conditions of quests look at.
    pub fn applicant(&self) -> tera_datacenter::Applicant {
        let character = self.character();
        tera_datacenter::Applicant {
            level: character.Level,
            class: character.Class,
            race: character.Race,
            item_level: self.stat_inputs.item_level,
        }
    }

    /// Experience gained toward the next level.
    pub fn level_exp(&self) -> i64 {
        self.state.exp
    }

    pub(crate) fn item_level(&self) -> f32 {
        self.stat_inputs.item_level
    }

    pub fn template_id(&self) -> u32 {
        let c = self.character();
        player_template_id(c.Race, c.Gender, c.Class)
    }

    pub fn load(&self) -> io::Result<Vec<Vec<u8>>> {
        let c = &self.state.character;
        let mut equipped = [0; 28];
        for (dest, index) in equipped
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([0, 3, 4, 5, 9, 10, 11])
        {
            dest.copy_from_slice(&c.Equipment[index * 4..index * 4 + 4]);
        }
        let mut dyes = [0; 32];
        for (dest, index) in dyes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([0, 3, 4, 5, 9, 10, 11, 12])
        {
            dest.copy_from_slice(&c.Dyes[index * 4..index * 4 + 4]);
        }
        let [x, y, z] = self.state.xyz;
        let level = c.Level.clamp(1, tera_assets::max_level());
        let login = S_LOGIN {
            Name: c.Name.clone(),
            Details: c.Details.clone(),
            Shape: c.Shape.clone(),
            DbId: c.Id,
            GameId: self.game_id(),
            TemplateId: self.template_id(),
            Equipped: equipped,
            Dyes: dyes,
            CostumeDye: c.CostumeDye,
            Styles: c.Styles,
            WeaponEnchant: c.WeaponEnchant,
            Appearance: c.Appearance,
            Appearance2: c.Appearance2,
            Level: level as i16,
            Exp: tera_assets::cumulative_exp(level, self.state.exp),
            LevelExp: self.state.exp,
            NextLevelExp: tera_assets::exp_to_next(level).unwrap_or(0),
            RestXp: self.rested.points,
            MaxRestXp: self.rested.most,
            ServerTime: self.clock.now() as u64,
            ..Default::default()
        };
        Ok(vec![
            S_SELECT_USER::default().encode()?,
            login.encode()?,
            S_LOAD_TOPO {
                Zone: self.state.zone,
                X: x,
                Y: y,
                Z: z,
                ..Default::default()
            }
            .encode()?,
        ])
    }

    pub fn handle(&mut self, code: u16, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        match code {
            opcode::C_LOAD_TOPO_FIN if !self.entered() => {
                self.first_entry = self.phase == VisitPhase::Selected;
                self.arrived_by_travel = self.phase == VisitPhase::Transferring
                    && !std::mem::take(&mut self.reviving_here);
                self.phase = VisitPhase::Present;
                self.way.begin(Instant::now());
                self.forget_noctenium_news();
                self.publish()?;
                let [x, y, z] = self.state.xyz;
                let mut frames = vec![
                    S_SPAWN_ME {
                        GameId: self.game_id(),
                        X: x,
                        Y: y,
                        Z: z,
                        Heading: self.state.heading,
                        ..Default::default()
                    }
                    .encode()?,
                    S_CURRENT_CHANNEL {
                        Zone: self.state.zone,
                        ..Default::default()
                    }
                    .encode()?,
                ];
                frames.extend(self.show_abnormalities()?);
                // On another map the client starts without the targets its party has marked. Who
                // enters the world hears of them with its place in the party.
                if !self.first_entry {
                    let marked = self.parties.lock().marked(self.state.character.Id)?;
                    frames.extend(marked);
                }
                self.resume_regeneration();
                Ok(frames)
            }
            opcode::C_PLAYER_LOCATION if self.entered() => {
                let request = C_PLAYER_LOCATION::decode(packet)?;
                let xyz = [request.X, request.Y, request.Z];
                let destination = [request.DestX, request.DestY, request.DestZ];
                if xyz
                    .into_iter()
                    .chain(destination)
                    .all(|value| value.is_finite() && value.abs() <= 1_000_000.0)
                {
                    // Nothing carries whom the server has in the air.
                    let in_shuttle = request.InShuttle != 0 && !self.airborne();
                    let reaction = self
                        .reaction_report
                        .swap(false, std::sync::atomic::Ordering::Relaxed);
                    let carried = in_shuttle || reaction;
                    let (xyz, leg, on_a_floor) = self.check_movement(
                        xyz,
                        destination,
                        request.MoveType,
                        in_shuttle,
                        carried,
                    )?;
                    let mut frames = self.missed_fall_off()?;
                    let falls = self.falls();
                    if !reaction {
                        frames.extend(self.go_by_ground(xyz, leg, on_a_floor, request.MoveType)?);
                    }
                    self.moving_at =
                        (request.MoveType != movement::MOVE_STOP && !reaction).then(Instant::now);
                    self.state.xyz = xyz;
                    self.state.heading = request.Heading;
                    let motion = S_USER_LOCATION {
                        GameId: self.game_id(),
                        X: xyz[0],
                        Y: xyz[1],
                        Z: xyz[2],
                        Heading: request.Heading,
                        LookDirection: request.LookDirection,
                        DestX: request.DestX,
                        DestY: request.DestY,
                        DestZ: request.DestZ,
                        MoveType: request.MoveType,
                        InShuttle: request.InShuttle != 0,
                        ..Default::default()
                    };
                    self.online
                        .lock()
                        .movement(self.character().Id, motion, !self.has_moved)?;
                    self.has_moved = true;
                    let recalled = self.fall_recall(xyz)?;
                    if !recalled.is_empty() {
                        frames.extend(recalled);
                        return Ok(frames);
                    }
                    // Who fell off its mount has paid for that.
                    if !falls {
                        frames.extend(self.fall_damage(xyz[2], request.MoveType, carried)?);
                    }
                    return Ok(frames);
                }
                Ok(vec![])
            }
            // Climbing: the client finds the climbable wall; the server confirms the start and
            // the end and relays the climber's position to the space.
            opcode::C_START_CLIMBING if self.entered() && !self.airborne() => {
                let (_, [x, y, z]) = self.location();
                let frame = S_START_CLIMBING {
                    GameId: self.game_id() as i64,
                    X: x,
                    Y: y,
                    Z: z,
                    Heading: self.heading(),
                    DestX: x,
                    DestY: y,
                    DestZ: z,
                    IsClimbing: true,
                }
                .encode()?;
                self.broadcast_space_except(&frame);
                Ok(vec![frame])
            }
            opcode::C_BROADCAST_CLIMBING if self.entered() && !self.airborne() => {
                let request = C_BROADCAST_CLIMBING::decode(packet)?;
                let xyz = [request.X, request.Y, request.Z];
                if xyz
                    .iter()
                    .any(|value| !value.is_finite() || value.abs() > 1_000_000.0)
                {
                    return Ok(Vec::new());
                }
                let heading = self.heading();
                self.go(xyz, true)?;
                self.set_action_position(xyz, heading);
                self.broadcast_space_except(
                    &S_BROADCAST_CLIMBING {
                        GameId: self.game_id(),
                        X: request.X,
                        Y: request.Y,
                        Z: request.Z,
                    }
                    .encode()?,
                );
                Ok(Vec::new())
            }
            opcode::C_END_CLIMBING if self.entered() && !self.airborne() => {
                let request = C_END_CLIMBING::decode(packet)?;
                let xyz = [request.X, request.Y, request.Z];
                if xyz
                    .iter()
                    .any(|value| !value.is_finite() || value.abs() > 1_000_000.0)
                {
                    return Ok(Vec::new());
                }
                self.go(xyz, true)?;
                self.set_action_position(xyz, request.Heading);
                let frame = S_START_CLIMBING {
                    GameId: self.game_id() as i64,
                    X: request.X,
                    Y: request.Y,
                    Z: request.Z,
                    Heading: request.Heading,
                    DestX: request.X,
                    DestY: request.Y,
                    DestZ: request.Z,
                    IsClimbing: false,
                }
                .encode()?;
                self.broadcast_space_except(&frame);
                Ok(vec![frame])
            }
            opcode::C_PLAYER_FLYING_LOCATION if self.entered() => {
                let request = C_PLAYER_FLYING_LOCATION::decode(packet)?;
                let xyz = [request.X, request.Y, request.Z];
                let others = [
                    [request.DestX, request.DestY, request.DestZ],
                    [request.ControlX, request.ControlY, request.ControlZ],
                    [request.DirX, request.DirY, request.DirZ],
                ];
                let mut values = xyz.iter().chain(others.iter().flatten());
                if values.any(|value| !value.is_finite() || value.abs() > 1_000_000.0) {
                    return Ok(Vec::new());
                }
                let heading =
                    (request.DirY.atan2(request.DirX) * (32_768.0 / std::f32::consts::PI)) as i16;
                let mut frames = self.missed_fall_off()?;
                let (counts, told) = self.soar(xyz, request.Type)?;
                frames.extend(told);
                if !counts {
                    return Ok(frames);
                }
                self.set_action_position(xyz, heading);
                // The way through the air is no fall.
                self.fall_recall_at = None;
                self.fall_last = None;
                let flight = S_USER_FLYING_LOCATION {
                    GameId: self.game_id(),
                    Type: request.Type,
                    X: request.X,
                    Y: request.Y,
                    Z: request.Z,
                    DestX: request.DestX,
                    DestY: request.DestY,
                    DestZ: request.DestZ,
                    ControlX: request.ControlX,
                    ControlY: request.ControlY,
                    ControlZ: request.ControlZ,
                    DirectionX: request.DirX,
                    DirectionY: request.DirY,
                    DirectionZ: request.DirZ,
                    ..Default::default()
                }
                .encode()?;
                self.show_soaring(flight)?;
                Ok(frames)
            }
            opcode::C_RETURN_TO_LOBBY => Ok(vec![
                S_PREPARE_RETURN_TO_LOBBY { Time: 0 }.encode()?,
                frame(opcode::S_RETURN_TO_LOBBY, &[])?,
            ]),
            opcode::C_SET_VISIBLE_RANGE if self.entered() && packet.len() >= 8 => {
                if let Ok(range) = i32::read(packet, &mut Cursor::at(packet, 4)) {
                    tracing::debug!(target: "world", "C_SET_VISIBLE_RANGE range={range}");
                }
                self.online.lock().reconcile(self.character().Id, true)?;
                Ok(Vec::new())
            }
            opcode::C_SOCIAL if self.entered() => {
                let request = C_SOCIAL::decode(packet)?;
                // The emotes of a costume need it.
                if self.catalog.items.is_costume_emote(request.Emote)
                    && !self.costume_emotes.contains(&request.Emote)
                {
                    return Ok(Vec::new());
                }
                let frame = S_SOCIAL {
                    Target: self.game_id(),
                    Animation: request.Emote,
                    ..Default::default()
                }
                .encode()?;
                let online = self.online.lock();
                for peer in online
                    .players
                    .values()
                    .filter(|peer| peer.displayed.contains(&self.character().Id))
                {
                    let _ = peer.mailbox.try_send(frame.clone());
                }
                Ok(vec![frame])
            }
            opcode::C_UNMOUNT_VEHICLE if self.entered() => self.set_mount(0, 0),
            _ => Ok(vec![]),
        }
    }

    pub fn entered(&self) -> bool {
        self.phase == VisitPhase::Present
    }
}
