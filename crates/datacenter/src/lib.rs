// SPDX-License-Identifier: AGPL-3.0-only
mod broker;
mod cache;
pub mod catalog;
mod combat;
mod combat_ai;
mod dungeon_events;
mod dynamic_geo;
pub mod export;
mod interactions;
mod items;
mod looks;
pub mod patcher;
mod runtime_extraction;
mod shared;
mod storefront;
pub mod terrain;
mod territory;
pub mod world_tables;
use aes::{
    Aes128,
    cipher::{BlockEncrypt, KeyInit},
};
pub use broker::{Broker, BrokerItem, ItemQuery, Limits};
pub use cache::{
    AbilityTransfer, AbnormalityStackTrigger, AbnormalityTick, Achievement, AchievementCondition,
    AdventureCoins, AdventureReward, AdventureRewards, AdventureRun, AdventureTicket, Applicant,
    Aura, Barrier, BranchOption, CareSlot, ClassRole, CoinLevel, Companion, CompanionAbility,
    CompanionAdventures, CompanionArea, CompanionFood, CompanionGrowth, CompanionTemplate,
    Companions, Composition, ConditionalPassive, CooldownCut, Crest, CrestOwner, Decomposition,
    DocumentPage, DungeonMatching, EncounterSpawn, Evolution, FixedOutput, FlightPath, FlightStage,
    FlightStep, FollowUp, FollowUpTime, GuildEffect, GuildPerk, GuildRules, HitCondition,
    HitRestore, HpChange, JournalQuest, JournalTask, LearnableSkill, MatchRole, MatchedDungeon,
    OptionChanges, OptionToken, PassiveRegeneration, PassiveTrigger, PayKind, PolishingEffect,
    PolishingScroll, QuestItemAmount, QuestNpc, QuestPosition, QuestReward, QuestRewardItem,
    QuestWorkObject, Rebirth, ReceivedAbnormality, Reflection, Reputation, ReputationGood,
    RequestKind, RequestLetter, RequestLimits, RequestPay, RequestPlace, RoleCounts,
    RuntimeCatalog, ShopCatalogItem, SkillCosts, SkillEffect, SkillPolishing, SkillReach,
    StaminaOnEnd, StatEffect, StatLink, SummonBonus, TaskKind, TeleportCondition,
    TeleportDestination, TickResource, TokenGroup, TokenKind, UseRestore, VILLAGER_SERVICE_BANKER,
    VILLAGER_SERVICE_BROKER, VanguardRequest, VanguardRules, VillageArrival, WeeklyBonus,
    WorkNpcSpawn, WorkOutcome, WornItem, current_ranks, skill_rank_key,
};
pub use cache::{
    BookLevel, BookReward, Card, CardRefusal, CardSet, CardSystem, Fusion, FusionKind, Mileage,
    Season,
};
pub use cache::{BoxContents, BoxDraw, BoxKind, GoodRange, ItemBox, Opener, Recipients};
pub use cache::{Conversion, Cube, Cubes, Refiner};
pub use cache::{FlightMove, FlightNeed, FlightPosition, NpcFlight, NpcInteraction};
pub use cache::{Material, Recipe};
pub use shared::SharedList;

pub use cache::{EpEffect, EpLevel, EpOwner, EpPage, EpPerk, EpPerkLevel, EpSystem};
pub use combat::{
    AbnormalityLanding, AreaHpChange, AreaReaction, AreasAt, BodyReaction, Burst, ChargeStage,
    CombatCatalog, ConfiguredNpcRule, ConfiguredSpawn, DamageType, FriendlyArea, FriendlySide,
    FriendlyStrike, GivenAbnormality, HitCylinder, LAST_STAGE_HOLD_MS, LootRule, NpcAggroRule,
    NpcAttackFallbacks, NpcAttackPhase, NpcAttackSkill, NpcBehaviorRule, NpcGift, NpcLaunch,
    NpcLootBag, NpcLootItem, NpcProjectile, NpcRandomMove, NpcSize, NpcSpawn, NpcTemplate,
    Overcharge, OwnSide, OwnSideChange, PUSHED_MOTION, PassiveTarget, PlayerSkill, ProjectileSpec,
    Push, SelfAbnormality, SkillAnimSeq, SkillArea, SkillConnection, SkillDash, SkillDefence,
    SkillImpact, SkillLaunch, SkillPlacement, Spread, StaminaDrain, SummonCommand,
    TargetAbnormality, TargetingCost, TypeFactors,
};
pub use combat_ai::{
    CategoryUse, Compare, NpcAiAction, NpcAiAttack, NpcAiCondition, NpcAiCounterFlee, NpcAiCut,
    NpcAiMove, NpcAiNewTarget, NpcAiNext, NpcAiNextTrigger, NpcAiPhase, NpcAiRage, NpcAiRotation,
    NpcAiSpawn, NpcAiSpawnMember, NpcAiSpawnTerritory, NpcAiSpeech, NpcAiTrigger,
    NpcAiTriggerWeight, NpcAiTurn, NpcAiWalk, NpcAiWeight, NpcCombatAi, NpcFlee, NpcParty,
    PICK_FIRST, PICK_RANDOM, TurnKind, WalkKind,
};
pub use dungeon_events::{
    DungeonEvent, DungeonEventAction, DungeonEventTask, DungeonEventTrigger, DungeonEvents,
    EventAbnormality, EventActionScript, EventFlag, EventGaugeChange, EventGoal, EventKillCount,
    EventLook, EventMessage, EventMove, EventNpc, EventNpcAi, EventNpcBody, EventNpcPart,
    EventNpcPose, EventNpcState, EventPartOpen, EventPatternList, EventRespawn, EventScene,
    EventSound, EventStateToggle, EventTerritory, EventTerritoryKill, EventTerritoryNpc,
    EventTerritoryToggle, EventTimer, EventTimerAction, EventTimerPoint, EventTurnAi, FLOOR_DRIFT,
    GaugeAction, GaugeCompare, NpcHpTrigger, QuestStep, gauge_key,
};
pub use dungeon_events::{
    FieldMission, GuideChange, MissionBring, MissionGuide, MissionHealth, MissionPlace,
    MissionPoint, MissionPointToggle, MissionSchedule, NpcHealthLoss, NpcSkillOrder,
};
pub use dynamic_geo::{DynamicGeo, GeoDoor, GeoShuttle, ShuttleStop};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
pub use interactions::{
    ActorTemplate, GatheringNode, QuestActor, QuestActorService, distance_squared,
};
pub use items::{
    CompanionItem, CostumeEmote, Crystal, CrystalPart, EquipmentCombatStats, ItemCatalog, ItemMix,
    ItemUseEffect, Mount, Recall, RecallTarget, Wearers, Wings,
};
pub use looks::{Coupon, DyeChoice, DyeList, FacePart, LookVoucher, Looks, Style};
use std::{
    io::{self, Read, Write},
    ops::Range,
};
pub use storefront::Storefront;
pub use territory::QuestArea;

pub const GF_KEY: [u8; 16] = [
    0x33, 0x47, 0xa1, 0x74, 0xf9, 0x04, 0x0d, 0x47, 0x68, 0xa0, 0xb0, 0x55, 0x58, 0xdc, 0x86, 0x6b,
];
pub const GF_IV: [u8; 16] = [
    0xe4, 0x90, 0x56, 0x28, 0x21, 0xaf, 0x3e, 0x11, 0x76, 0xc9, 0x8d, 0x3c, 0xb9, 0xec, 0x46, 0x01,
];

fn malformed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid DataCenter image")
}

fn cfb(bytes: &mut [u8], key: &[u8; 16], iv: &[u8; 16], encrypt: bool) {
    let cipher = Aes128::new(key.into());
    let mut feedback = *iv;
    for chunk in bytes.chunks_mut(16) {
        cipher.encrypt_block((&mut feedback).into());
        for (byte, mask) in chunk.iter_mut().zip(&mut feedback) {
            let input = *byte;
            *byte ^= *mask;
            *mask = if encrypt { *byte } else { input };
        }
    }
}

pub fn unpack(mut encrypted: Vec<u8>, key: &[u8; 16], iv: &[u8; 16]) -> io::Result<Vec<u8>> {
    cfb(&mut encrypted, key, iv, false);
    let mut raw = Vec::new();
    ZlibDecoder::new(encrypted.get(4..).ok_or_else(malformed)?).read_to_end(&mut raw)?;
    Ok(raw)
}

pub fn pack(raw: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> io::Result<Vec<u8>> {
    let len = u32::try_from(raw.len()).map_err(|_| malformed())?;
    let mut encoder = ZlibEncoder::new(len.to_le_bytes().to_vec(), Compression::default());
    encoder.write_all(raw)?;
    let mut output = encoder.finish()?;
    cfb(&mut output, key, iv, true);
    Ok(output)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, len: usize) -> io::Result<Range<usize>> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|&n| n <= self.bytes.len())
            .ok_or_else(malformed)?;
        let range = self.pos..end;
        self.pos = end;
        Ok(range)
    }

    fn count(&mut self) -> io::Result<usize> {
        let range = self.take(4)?;
        Ok(u32::from_le_bytes(self.bytes[range].try_into().unwrap()) as usize)
    }

    fn segments(&mut self, width: usize) -> io::Result<Vec<Range<usize>>> {
        let n = self.count()?;
        let mut segments = Vec::new();
        for _ in 0..n {
            let count = self.count()?;
            self.take(4)?;
            segments.push(self.take(count.checked_mul(width).ok_or_else(malformed)?)?);
        }
        Ok(segments)
    }

    fn strings(&mut self, buckets: usize) -> io::Result<StringTable> {
        let segments = self.segments(2)?;
        for _ in 0..buckets {
            let count = self.count()?;
            self.take(count.checked_mul(16).ok_or_else(malformed)?)?;
        }
        let count = self.count()?.saturating_sub(1);
        Ok(StringTable {
            segments,
            addresses: self.take(count * 4)?,
        })
    }
}

struct StringTable {
    segments: Vec<Range<usize>>,
    addresses: Range<usize>,
}

pub struct Document {
    bytes: Vec<u8>,
    pub version: u32,
    elements: Vec<Range<usize>>,
    attributes: Vec<Range<usize>>,
    names: StringTable,
    strings: StringTable,
}

fn word(bytes: &[u8], pos: usize) -> usize {
    u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize
}

#[derive(Clone, Copy)]
pub struct Element<'a>(&'a [u8]);

#[derive(Debug)]
pub enum Value {
    Integer(u32),
    Float(f32),
    Bool(bool),
    Text(String),
}

impl Document {
    pub fn parse(bytes: Vec<u8>) -> io::Result<Self> {
        let mut r = Reader {
            bytes: &bytes,
            pos: 0,
        };
        r.take(12)?;
        let version = r.count()? as u32;
        r.take(16)?;
        let unknown = r.count()?;
        r.take(unknown * 8)?;
        let attributes = r.segments(12)?;
        let elements = r.segments(24)?;
        let strings = r.strings(1024)?;
        let names = r.strings(512)?;
        let document = Self {
            bytes,
            version,
            elements,
            attributes,
            names,
            strings,
        };
        document.root()?;
        Ok(document)
    }

    fn text(&self, table: &StringTable, addr: &[u8]) -> io::Result<String> {
        Ok(char::decode_utf16(self.text_units(table, addr)?)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect())
    }

    fn text_units(
        &self,
        table: &StringTable,
        addr: &[u8],
    ) -> io::Result<impl Iterator<Item = u16> + '_> {
        let seg = table.segments.get(word(addr, 0)).ok_or_else(malformed)?;
        let bytes = self.bytes[seg.clone()]
            .get(word(addr, 2) * 2..)
            .ok_or_else(malformed)?;
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes(*p))
            .take_while(|&w| w != 0))
    }

    fn name_address(&self, index: usize) -> io::Result<Option<&[u8]>> {
        if index == 0 {
            return Ok(None);
        }
        let pos = (index - 1) * 4;
        self.bytes[self.names.addresses.clone()]
            .get(pos..pos + 4)
            .map(Some)
            .ok_or_else(malformed)
    }

    fn name_at(&self, index: usize) -> io::Result<String> {
        self.name_address(index)?
            .map(|address| self.text(&self.names, address))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub fn name(&self, element: Element<'_>) -> io::Result<String> {
        self.name_at(word(element.0, 0))
    }

    pub fn root(&self) -> io::Result<Element<'_>> {
        let seg = self.elements.first().ok_or_else(malformed)?;
        Ok(Element(
            self.bytes[seg.clone()].get(..24).ok_or_else(malformed)?,
        ))
    }

    fn records(
        &self,
        segments: &[Range<usize>],
        addr: &[u8],
        count: usize,
        width: usize,
    ) -> io::Result<&[u8]> {
        if count == 0 {
            return Ok(&[]);
        }
        let start = word(addr, 2) * width;
        let seg = segments.get(word(addr, 0)).ok_or_else(malformed)?;
        self.bytes[seg.clone()]
            .get(start..start + count * width)
            .ok_or_else(malformed)
    }

    pub fn children(&self, parent: Element<'_>) -> io::Result<impl Iterator<Item = Element<'_>>> {
        Ok(self
            .records(&self.elements, &parent.0[16..], word(parent.0, 6), 24)?
            .as_chunks::<24>()
            .0
            .iter()
            .map(|record| Element(record)))
    }

    fn attribute_records(&self, element: Element<'_>) -> io::Result<&[[u8; 12]]> {
        Ok(self
            .records(&self.attributes, &element.0[8..], word(element.0, 4), 12)?
            .as_chunks::<12>()
            .0)
    }

    pub fn attributes(&self, element: Element<'_>) -> io::Result<Vec<(String, Value)>> {
        self.attribute_records(element)?
            .iter()
            .map(|a| {
                let raw = u32::from_le_bytes(a[4..8].try_into().unwrap());
                let val = match word(a, 2) {
                    1 => Value::Integer(raw),
                    2 => Value::Float(f32::from_bits(raw)),
                    5 => Value::Bool(raw != 0),
                    _ => Value::Text(self.text(&self.strings, &a[4..])?),
                };
                Ok((self.name_at(word(a, 0))?, val))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_roundtrip() {
        let data = b"DataCenter with a partial final block";
        assert_eq!(
            unpack(pack(data, &GF_KEY, &GF_IV).unwrap(), &GF_KEY, &GF_IV).unwrap(),
            data
        );
    }
}
