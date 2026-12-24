// SPDX-License-Identifier: AGPL-3.0-only

pub(crate) mod ace;
pub(crate) mod binding;
pub(crate) mod boards;
pub(crate) mod boxes;
pub(crate) mod broker;
pub(crate) mod cards;
pub(crate) mod channels;
pub(crate) mod client_options;
pub(crate) mod coins;
mod combining;
pub(crate) mod companions;
pub(crate) mod consumables;
pub(crate) mod crafting;
pub(crate) mod currency_shop;
pub(crate) mod dialog;
pub(crate) mod dismantling;
pub(crate) mod dressing_room;
pub(crate) mod duel;
pub(crate) mod dungeons;
pub(crate) mod emotes;
pub(crate) mod enchant_scrolls;
pub(crate) mod enchanting;
pub(crate) mod ep;

pub(crate) mod campfires;
pub(crate) mod cubes;
mod etching;
pub(crate) mod evolution;
pub(crate) mod expansion;
pub(crate) mod fishing;
pub(crate) mod gathering;
pub(crate) mod gear;
pub(crate) mod glyphs;
pub(crate) mod gm;
pub(crate) mod group_duel;
pub(crate) mod guardian;
pub(crate) mod guild;
pub(crate) mod ingame_store;
pub(crate) mod interactions;
pub(crate) mod inventory;
pub(crate) mod item_sections;
pub(crate) mod lobby;
pub(crate) mod looks;
pub(crate) mod mail;
pub(crate) mod matching;
pub(crate) mod merchant;
pub(crate) mod name_cards;
pub(crate) mod noctenium;
pub(crate) mod options;
pub(crate) mod paperdoll;
pub(crate) mod party;
pub(crate) mod peers;
pub(crate) mod polishing;
pub(crate) mod proficiency;
pub(crate) mod quests;
pub(crate) mod rankings;
pub(crate) mod repair;
pub(crate) mod resurrection;
pub(crate) mod retry;
pub(crate) mod rewards;
pub(crate) mod services;
pub(crate) mod social;
pub(crate) mod teleports;
pub(crate) mod text;
pub(crate) mod trade;
pub(crate) mod training;
pub(crate) mod travel;
pub(crate) mod unavailable;
pub(crate) mod vanguard;
pub(crate) mod work_objects;

use std::io;

use tera_protocol::{
    invalid, opcode,
    packets::*,
    wire::{Cursor, Packet, Record},
};

struct RawPacket<const OPCODE: u16>;

impl<const OPCODE: u16> Record for RawPacket<OPCODE> {
    fn write(&self, _: &mut Vec<u8>) -> io::Result<()> {
        Ok(())
    }

    fn read(_: &[u8], _: &mut Cursor) -> io::Result<Self> {
        Err(invalid())
    }
}

impl<const OPCODE: u16> Packet for RawPacket<OPCODE> {
    const OPCODE: u16 = OPCODE;
}

type SelectUserPacket = RawPacket<{ opcode::C_SELECT_USER }>;
type LoadTopologyPacket = RawPacket<{ opcode::C_LOAD_TOPO_FIN }>;
type ReturnLobbyPacket = RawPacket<{ opcode::C_RETURN_TO_LOBBY }>;
type UpdateFriendPacket = RawPacket<{ opcode::C_UPDATE_FRIEND_INFO }>;
type InviteGuildListPacket = RawPacket<{ opcode::C_REQUEST_INVITE_GUILD_LIST }>;
type GuildAdvertListPacket = RawPacket<{ opcode::C_REQUEST_GUILD_WANTED_WRITING_LIST }>;
type GuildApplyListPacket = RawPacket<{ opcode::C_GUILD_APPLY_LIST }>;
type GuildPerkListPacket = RawPacket<{ opcode::C_REQUEST_GUILD_PERK_LIST }>;
type LeaveGuildPacket = RawPacket<{ opcode::C_LEAVE_GUILD }>;
type GuildWarWindowPacket = RawPacket<{ opcode::C_OPEN_GUILD_WAR_WINDOW }>;
type DestroyGuildPacket = RawPacket<{ opcode::C_DESTROY_GUILD }>;
type ExitPacket = RawPacket<{ opcode::C_EXIT }>;
type CancelExitPacket = RawPacket<{ opcode::C_CANCEL_EXIT }>;
type CancelLobbyPacket = RawPacket<{ opcode::C_CANCEL_RETURN_TO_LOBBY }>;
type GetUserListPacket = RawPacket<{ opcode::C_GET_USER_LIST }>;
type LobbyCoinsPacket = RawPacket<{ opcode::C_LOBBY_REFRESH_ACTPOINT }>;
type CanCreateUserPacket = RawPacket<{ opcode::C_CAN_CREATE_USER }>;
type DeleteUserPacket = RawPacket<{ opcode::C_DELETE_USER }>;
type CheckVersionPacket = RawPacket<{ opcode::C_CHECK_VERSION }>;
type LoginArbiterPacket = RawPacket<{ opcode::C_LOGIN_ARBITER }>;
type GameStatPingPacket = RawPacket<{ opcode::C_REQUEST_GAMESTAT_PING }>;
type GuardPolicyPacket = RawPacket<{ opcode::C_GUARD_PK_POLICY }>;
type ServerTimePacket = RawPacket<{ opcode::C_SERVER_TIME }>;
type DashLocationPacket = RawPacket<{ opcode::C_NOTIFY_LOCATION_IN_DASH }>;
type WebShopPacket = RawPacket<{ opcode::C_SHOW_AWESOMIUMWEB_SHOP }>;
type PlaytimePacket = RawPacket<{ opcode::C_REQUEST_PLAYTIME }>;
type RightItemsPacket = RawPacket<{ opcode::C_REQUEST_RIGHT_ITEM_LIST }>;
type AceShopPacket = RawPacket<{ opcode::C_VIEW_DUNGEONWORK_STORE }>;
type CancelRetryPacket = RawPacket<{ opcode::C_CANCEL_DUNGEON_RETRY }>;
type DungeonWorkListPacket = RawPacket<{ opcode::C_REQUEST_DUNGEON_WORK_LIST }>;
type DungeonWorkLeavePacket = RawPacket<{ opcode::C_DUNGEON_WORK_LEAVE }>;
type LoginRewardInfoPacket = RawPacket<{ opcode::C_REQUEST_STACK_ATTENDANCE_EVENT_INFO_UPDATE }>;
type ReturnGiftPacket = RawPacket<{ opcode::C_RETURN_USER_GIFT }>;
type EventGuidePacket = RawPacket<{ opcode::C_EVENT_GUIDE }>;
type AchievementListPacket = RawPacket<{ opcode::C_REQUEST_ACHIEVEMENT_LIST }>;
type SkillLearnListPacket = RawPacket<{ opcode::C_SKILL_LEARN_LIST }>;
type SkillPolishingListPacket = RawPacket<{ opcode::C_RQ_SKILL_POLISHING_LIST }>;
type SkillPolishingExpPacket = RawPacket<{ opcode::C_RQ_SKILL_POLISHING_EXP_INFO }>;
type MoreCardPresetsPacket = RawPacket<{ opcode::C_REQUEST_INCREASE_CARD_PRESET }>;
type OwnCardSetsPacket = RawPacket<{ opcode::C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA }>;
type MileageRewardPacket = RawPacket<{ opcode::C_RQ_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD }>;
type EpInfoPacket = RawPacket<{ opcode::C_LOAD_EP_INFO }>;
type ClassEnhanceListPacket = RawPacket<{ opcode::C_CLASS_ENHANCE_SKILL_LIST }>;
type StoreProductsPacket = RawPacket<{ opcode::C_REQUEST_INGAMESTORE_PRODUCT_LIST }>;
type FacialPacket = RawPacket<{ opcode::C_FACIAL_ATTACHMENT }>;
type SerenGuidePacket = RawPacket<{ opcode::C_REQUEST_SEREN_GUIDE }>;
type MeetBossPacket = RawPacket<{ opcode::C_MEET_BOSS_INFO }>;
type ProjectileHitPacket = RawPacket<{ opcode::C_HIT_USER_PROJECTILE }>;
type ClientLogPacket = RawPacket<{ opcode::C_CLIENT_LOG }>;
type HardwareInfoPacket = RawPacket<{ opcode::C_HARDWARE_INFO }>;
type ContentsPlaytimePacket = RawPacket<{ opcode::C_UPDATE_CONTENTS_PLAYTIME }>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    SelectUser,
    WorldVisit,
    Combat,
    NpcDialog,
    WorkObject,
    Gathering,
    Fishing,
    Consumable,
    Enchanting,
    Mail,
    InGameStore,
    Merchant,
    Broker,
    Warehouse,
    Inventory,
    Journal,
    Services,
    Travel,
    AccountSettings,
    UserSettings,
    ClientOptions,
    SectionVisit,
    Social,
    Chat,
    Channels,
    Interactions,
    NameCards,
    Cards,
    Trade,
    Companions,
    /// Vouchers that change a character.
    Looks,
    /// The state of skill polishing; what changes it belongs to [`Self::Enchanting`].
    Polishing,
    /// The state of enhancement points, as [`Self::Polishing`].
    EpInfo,
    /// Vanguard requests and reputation.
    Vanguard,
    /// Guardian Legion missions, their points and rewards.
    Guardian,
    Party,
    Matching,
    Guild,
    System,
    Lobby,
    Handshake,
    /// Requests that need no reply.
    Ignore,
}

impl Handler {
    /// Profiling scope name of the handler group.
    pub fn scope(self) -> &'static str {
        match self {
            Self::SelectUser => "session.route.select_user",
            Self::WorldVisit => "session.route.world_visit",
            Self::Combat => "session.route.combat",
            Self::NpcDialog => "session.route.npc_dialog",
            Self::WorkObject => "session.route.work_object",
            Self::Gathering => "session.route.gathering",
            Self::Fishing => "session.route.fishing",
            Self::Consumable => "session.route.consumable",
            Self::Enchanting => "session.route.enchanting",
            Self::Mail => "session.route.mail",
            Self::InGameStore => "session.route.ingame_store",
            Self::Warehouse => "session.route.warehouse",
            Self::Merchant => "session.route.merchant",
            Self::Broker => "session.route.broker",
            Self::Inventory => "session.route.inventory",
            Self::Journal => "session.route.journal",
            Self::Services => "session.route.services",
            Self::Travel => "session.route.travel",
            Self::AccountSettings => "session.route.account_settings",
            Self::UserSettings => "session.route.user_settings",
            Self::ClientOptions => "session.route.client_options",
            Self::SectionVisit => "session.route.section_visit",
            Self::Social => "session.route.social",
            Self::Chat => "session.route.chat",
            Self::Channels => "session.route.channels",
            Self::Interactions => "session.route.interactions",
            Self::NameCards => "session.route.name_cards",
            Self::Cards => "session.route.cards",
            Self::Trade => "session.route.trade",
            Self::Polishing => "session.route.polishing",
            Self::EpInfo => "session.route.ep_info",
            Self::Vanguard => "session.route.vanguard",
            Self::Guardian => "session.route.guardian",
            Self::Companions => "session.route.companions",
            Self::Looks => "session.route.looks",
            Self::Party => "session.route.party",
            Self::Matching => "session.route.matching",
            Self::Guild => "session.route.guild",
            Self::System => "session.route.system",
            Self::Lobby => "session.route.lobby",
            Self::Handshake => "session.route.handshake",
            Self::Ignore => "session.route.ignore",
        }
    }
}

macro_rules! register {
    ($($opcode:ident => $packet:ty => $handler:ident),+ $(,)?) => {{
        const _: () = {
            $(assert!(<$packet as Packet>::OPCODE == opcode::$opcode);)+
        };
        const ROUTES: &[(u16, Handler)] = &[
            $((
                <$packet as Packet>::OPCODE,
                Handler::$handler,
            )),+
        ];
        ROUTES
    }};
}

pub struct Registry;

impl Registry {
    fn entries() -> &'static [(u16, Handler)] {
        register! {
            C_SELECT_USER => SelectUserPacket => SelectUser,
            C_LOAD_TOPO_FIN => LoadTopologyPacket => WorldVisit,
            C_PLAYER_LOCATION => C_PLAYER_LOCATION => WorldVisit,
            C_NOTIFY_LOCATION_IN_REACTION => C_NOTIFY_LOCATION_IN_REACTION => WorldVisit, // coverage: partial
            C_UPDATE_REACTION_POS => C_UPDATE_REACTION_POS => WorldVisit, // coverage: partial
            C_RETURN_TO_LOBBY => ReturnLobbyPacket => WorldVisit,
            C_SET_VISIBLE_RANGE => C_SET_VISIBLE_RANGE => WorldVisit,
            C_SOCIAL => C_SOCIAL => WorldVisit,
            C_UNMOUNT_VEHICLE => C_UNMOUNT_VEHICLE => WorldVisit,
            C_PLAYER_FLYING_LOCATION => C_PLAYER_FLYING_LOCATION => WorldVisit,
            C_START_CLIMBING => C_START_CLIMBING => WorldVisit,
            C_BROADCAST_CLIMBING => C_BROADCAST_CLIMBING => WorldVisit,
            C_END_CLIMBING => C_END_CLIMBING => WorldVisit,
            C_START_SKILL => C_START_SKILL => Combat,
            C_START_INSTANCE_SKILL => C_START_INSTANCE_SKILL => Combat,
            C_START_INSTANCE_SKILL_EX => C_START_INSTANCE_SKILL_EX => Combat,
            C_START_COMBO_INSTANT_SKILL => C_START_COMBO_INSTANT_SKILL => Combat,
            C_START_TARGETED_SKILL => C_START_TARGETED_SKILL => Combat,
            C_PRESS_SKILL => C_PRESS_SKILL => Combat,
            C_NOTIMELINE_SKILL => C_NOTIMELINE_SKILL => Combat,
            C_CANCEL_SKILL => C_CANCEL_SKILL => Combat,
            C_NOTIFY_LOCATION_IN_ACTION => C_NOTIFY_LOCATION_IN_ACTION => Combat,
            C_NOTIFY_LOCATION_IN_DASH => DashLocationPacket => Combat,
            C_SET_TARGET_INFO => C_SET_TARGET_INFO => Combat,
            C_REQUEST_BOSS_GAGE_INFO => C_REQUEST_BOSS_GAGE_INFO => Combat,
            C_CAN_LOCKON_TARGET => C_CAN_LOCKON_TARGET => Combat,
            C_CANCEL_LOCKON_TARGET => C_CANCEL_LOCKON_TARGET => Combat,
            C_REVIVE_NOW => C_REVIVE_NOW => Combat,
            C_CANCEL_REVIVE => C_CANCEL_REVIVE => Combat,
            C_CANCEL_DUNGEON_RETRY => CancelRetryPacket => Combat,
            C_REQUEST_ABNORMALITY_TOOLTIP_VALUE => C_REQUEST_ABNORMALITY_TOOLTIP_VALUE => Combat,
            C_TRY_LOOT_DROPITEM => C_TRY_LOOT_DROPITEM => Combat,
            C_NPC_CONTACT => C_NPC_CONTACT => NpcDialog,
            C_DIALOG => C_DIALOG => NpcDialog,
            C_DIALOG_EVENT => C_DIALOG_EVENT => NpcDialog,
            C_COMPLETE_QUEST => C_COMPLETE_QUEST => NpcDialog,
            C_PREPARE_WORKOBJECT => C_PREPARE_WORKOBJECT => WorkObject,
            C_END_MOVIE => C_END_MOVIE => WorkObject,
            C_COLLECTION_PICKSTART => C_COLLECTION_PICKSTART => Gathering,
            C_COLLECTION_PICKEND => C_COLLECTION_PICKEND => Gathering,
            C_CAST_FISHING_ROD => C_CAST_FISHING_ROD => Fishing,
            C_START_FISHING_MINIGAME => C_START_FISHING_MINIGAME => Fishing,
            C_END_FISHING_MINIGAME => C_END_FISHING_MINIGAME => Fishing,
            C_STOP_FISHING => C_STOP_FISHING => Fishing,
            C_USE_ITEM => C_USE_ITEM => Consumable,
            C_GACHA_TRY => C_GACHA_TRY => Consumable,
            C_START_PRODUCE => C_START_PRODUCE => Consumable,
            C_SET_RECIPE_BOOKMARK => C_SET_RECIPE_BOOKMARK => Consumable,
            C_PROMOTION_START => C_PROMOTION_START => Consumable,
            C_PROMOTION_INFO => C_PROMOTION_INFO => Consumable,
            C_PROMOTION_CANCEL => C_PROMOTION_CANCEL => Consumable,
            C_PROMOTION_RESET => C_PROMOTION_RESET => Consumable,
            C_GACHA_CANCEL => C_GACHA_CANCEL => Consumable,
            C_MERGE_ITEM => C_MERGE_ITEM => Consumable,
            C_MERGE_ITEM_EXECUTE => C_MERGE_ITEM_EXECUTE => Consumable,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Consumable,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Enchanting,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Enchanting,
            C_REGISTER_EVOLUTION_ITEM => C_REGISTER_EVOLUTION_ITEM => Enchanting,
            C_UNREGISTER_EVOLUTION_ITEM => C_UNREGISTER_EVOLUTION_ITEM => Enchanting,
            C_START_EVOLUTION => C_START_EVOLUTION => Enchanting,
            C_REQUEST_EVOLUTION => C_REQUEST_EVOLUTION => Enchanting,
            C_RQ_SKILL_POLISHING_LIST => SkillPolishingListPacket => Polishing,
            C_RQ_SKILL_POLISHING_EXP_INFO => SkillPolishingExpPacket => Polishing,
            C_RQ_SKILL_POLISHING_UNLOCK_OPTION => C_RQ_SKILL_POLISHING_UNLOCK_OPTION => Enchanting,
            C_RQ_SKILL_POLISHING_UPGRADE_LEVEL => C_RQ_SKILL_POLISHING_UPGRADE_LEVEL => Enchanting,
            C_RQ_SKILL_POLISHING_CHANGE_OPTION => C_RQ_SKILL_POLISHING_CHANGE_OPTION => Enchanting,
            C_RQ_CHANGE_CARD_COMPOSE_CONTRACT_MODE => C_RQ_CHANGE_CARD_COMPOSE_CONTRACT_MODE => Enchanting,
            C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT => C_RQ_ADD_ITEM_TO_CARD_COMPOSE_CONTRACT => Enchanting,
            C_RQ_DEL_ITEM_FROM_CARD_COMPOSE_CONTRACT => C_RQ_DEL_ITEM_FROM_CARD_COMPOSE_CONTRACT => Enchanting,
            C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT => C_RQ_EXECUTE_CARD_COMPOSE_CONTRACT => Enchanting,
            C_RQ_RECEIVE_CARD_COMPOSE_MILEAGE_POINTS_REWARD => MileageRewardPacket => Enchanting,
            C_MOUNT_CARD => C_MOUNT_CARD => Cards,
            C_UNMOUNT_CARD => C_UNMOUNT_CARD => Cards,
            C_CHANGE_CARD_PRESET => C_CHANGE_CARD_PRESET => Cards,
            C_REQUEST_INCREASE_CARD_PRESET => MoreCardPresetsPacket => Cards,
            C_ACTIVATE_CARD_COMBINE_LIST => C_ACTIVATE_CARD_COMBINE_LIST => Cards,
            C_DEACTIVATE_CARD_COMBINE_LIST => C_DEACTIVATE_CARD_COMBINE_LIST => Cards,
            C_REQUEST_MY_ACTIVATE_CARD_COMBINE_LIST_DATA => OwnCardSetsPacket => Cards,
            C_REQUEST_OTHERS_ACTIVATE_CARD_COMBINE_LIST_DATA_WITH_GAMEID => C_REQUEST_OTHERS_ACTIVATE_CARD_COMBINE_LIST_DATA_WITH_GAMEID => Cards,
            C_REQUEST_OTHERS_CARD_DATA => C_REQUEST_OTHERS_CARD_DATA => Cards,
            C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID => C_REQUEST_OTHERS_CARD_DATA_WITH_GAMEID => Cards,
            C_RECEIVE_COLLECTION_BOOK_REWARD => C_RECEIVE_COLLECTION_BOOK_REWARD => Cards,
            C_LOAD_EP_INFO => EpInfoPacket => EpInfo,
            C_LEARN_EP_PERK => C_LEARN_EP_PERK => Enchanting,
            C_LOAD_EP_PAGE => C_LOAD_EP_PAGE => Enchanting,
            C_EXPAND_EP_PAGE => C_EXPAND_EP_PAGE => Enchanting,
            C_REQUEST_RESET_EPPERK => C_REQUEST_RESET_EPPERK => Enchanting,
            C_EXPAND_INVEN_POCKET => C_EXPAND_INVEN_POCKET => Enchanting,
            C_UNLOCK_POCKET => C_UNLOCK_POCKET => Enchanting,
            C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT => C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT => Enchanting,
            C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT => C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT => Enchanting,
            C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT => C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT => Enchanting,
            C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION => C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION => Enchanting,
            C_RQ_COMMIT_DECOMPOSITION_CONTRACT => C_RQ_COMMIT_DECOMPOSITION_CONTRACT => Enchanting,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Mail,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Mail,
            C_SET_SEND_PARCEL_ITEM => C_SET_SEND_PARCEL_ITEM => Mail,
            C_SEND_PARCEL => C_SEND_PARCEL => Mail,
            C_SET_SEND_PARCEL_TYPE => C_SET_SEND_PARCEL_TYPE => Mail,
            C_SET_SEND_PARCEL_MONEY => C_SET_SEND_PARCEL_MONEY => Mail,
            C_CLEAR_SEND_PARCEL => C_CLEAR_SEND_PARCEL => Mail,
            C_CLOSE_SEND_PARCEL => C_CLOSE_SEND_PARCEL => Mail,
            C_RECV_PARCEL_EX => C_RECV_PARCEL_EX => Mail,
            C_RECV_PARCEL_ALL => C_RECV_PARCEL_ALL => Mail,
            C_RETURN_PARCEL => C_RETURN_PARCEL => Mail,
            C_BIND_ITEM_BEGIN_PROGRESS => C_BIND_ITEM_BEGIN_PROGRESS => Enchanting,
            C_BIND_ITEM_EXECUTE => C_BIND_ITEM_EXECUTE => Enchanting,
            C_CHANGE_ITEM_PASSIVE_LIST => C_CHANGE_ITEM_PASSIVE_LIST => Enchanting,
            C_RANDOM_OPTION_CHANGE_USE_TOKEN => C_RANDOM_OPTION_CHANGE_USE_TOKEN => Enchanting,
            C_RANDOM_OPTION_CHANGE_CANCEL => C_RANDOM_OPTION_CHANGE_CANCEL => Enchanting,
            C_RANDOM_OPTION_CHANGE_RESET => C_RANDOM_OPTION_CHANGE_RESET => Enchanting,
            C_REQUEST_EQUIPMENT_INHERITANCE => C_REQUEST_EQUIPMENT_INHERITANCE => Enchanting,
            C_REQUEST_OPEN_DUAL_OPTION_MATERIAL_INFO => C_REQUEST_OPEN_DUAL_OPTION_MATERIAL_INFO => Enchanting,
            C_REQUEST_OPEN_DUAL_OPTION => C_REQUEST_OPEN_DUAL_OPTION => Enchanting,
            C_REQUEST_CHANGE_DUAL_OPTION_IDX => C_REQUEST_CHANGE_DUAL_OPTION_IDX => Enchanting,
            C_REGISTER_COMBINE_ITEM => C_REGISTER_COMBINE_ITEM => Enchanting,
            C_UNREGISTER_COMBINE_ITEM => C_UNREGISTER_COMBINE_ITEM => Enchanting,
            C_COMBINE_ITEM => C_COMBINE_ITEM => Enchanting,
            C_MYTHICCRAFT_REGISTER_TARGET_ITEM => C_MYTHICCRAFT_REGISTER_TARGET_ITEM => Enchanting,
            C_MYTHICCRAFT_REGISTER_MATERIAL_ITEM => C_MYTHICCRAFT_REGISTER_MATERIAL_ITEM => Enchanting,
            C_MYTHICCRAFT_UNREGISTER_TARGET_ITEM => C_MYTHICCRAFT_UNREGISTER_TARGET_ITEM => Enchanting,
            C_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM => C_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM => Enchanting,
            C_START_MYTHICCRAFT => C_START_MYTHICCRAFT => Enchanting,
            C_REQUEST_MYTHICCRAFT => C_REQUEST_MYTHICCRAFT => Enchanting,
            C_EQUIPMENT_ENCHANT_SCROLL_USE => C_EQUIPMENT_ENCHANT_SCROLL_USE => Enchanting,
            C_PREMIUM_COMPOSE_ADD_ITEM => C_PREMIUM_COMPOSE_ADD_ITEM => Enchanting,
            C_PREMIUM_COMPOSE_DEL_ITEM => C_PREMIUM_COMPOSE_DEL_ITEM => Enchanting,
            C_PREMIUM_COMPOSE_RESET => C_PREMIUM_COMPOSE_RESET => Enchanting,
            C_PREMIUM_COMPOSE_TRY => C_PREMIUM_COMPOSE_TRY => Enchanting,
            C_PREMIUM_COMPOSE_CANCEL => C_PREMIUM_COMPOSE_CANCEL => Enchanting,
            C_ITEMSYNTHESIZER_REQUEST_MATERIAL => C_ITEMSYNTHESIZER_REQUEST_MATERIAL => Enchanting,
            C_ITEMSYNTHESIZER_REQUEST_START => C_ITEMSYNTHESIZER_REQUEST_START => Enchanting,
            C_ITEMSYNTHESIZER_REQUEST_CANCEL => C_ITEMSYNTHESIZER_REQUEST_CANCEL => Enchanting,
            C_REGISTER_ENCHANT_ITEM => C_REGISTER_ENCHANT_ITEM => Enchanting,
            C_UNREGISTER_ENCHANT_ITEM => C_UNREGISTER_ENCHANT_ITEM => Enchanting,
            C_START_ENCHANT => C_START_ENCHANT => Enchanting,
            C_REQUEST_ENCHANT => C_REQUEST_ENCHANT => Enchanting,
            C_REGISTER_REPAIR_ITEM => C_REGISTER_REPAIR_ITEM => Enchanting,
            C_UNREGISTER_REPAIR_ITEM => C_UNREGISTER_REPAIR_ITEM => Enchanting,
            C_START_REPAIR_ITEM => C_START_REPAIR_ITEM => Enchanting,
            C_REQUEST_REPAIR_ITEM => C_REQUEST_REPAIR_ITEM => Enchanting,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => InGameStore,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => InGameStore,
            C_SHOW_AWESOMIUMWEB_SHOP => WebShopPacket => InGameStore,
            C_REQUEST_INGAMESTORE_PRODUCT_LIST => StoreProductsPacket => InGameStore,
            C_REQUEST_INGAMESTORE_PRODUCT_DETAIL => C_REQUEST_INGAMESTORE_PRODUCT_DETAIL => InGameStore,
            C_BUY_INGAMESTORE_TCATPRODUCT => C_BUY_INGAMESTORE_TCATPRODUCT => InGameStore,
            C_BUY_INGAMESTORE_MONEYPRODUCT => C_BUY_INGAMESTORE_MONEYPRODUCT => InGameStore,
            C_STYLE_SHOP_BUY_REPUTATION_ITEM => C_STYLE_SHOP_BUY_REPUTATION_ITEM => InGameStore,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Merchant,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Merchant,
            C_STORE_BUY_ADD_BASKET => C_STORE_BUY_ADD_BASKET => Merchant,
            C_STORE_SELL_ADD_BASKET => C_STORE_SELL_ADD_BASKET => Merchant,
            C_STORE_COMMIT => C_STORE_COMMIT => Merchant,
            C_STORE_BUY_DEL_BASKET => C_STORE_BUY_DEL_BASKET => Merchant,
            C_STORE_SELL_DEL_BASKET => C_STORE_SELL_DEL_BASKET => Merchant,
            C_MEDAL_STORE_BUY_ADD_BASKET => C_MEDAL_STORE_BUY_ADD_BASKET => Merchant,
            C_MEDAL_STORE_BUY_DEL_BASKET => C_MEDAL_STORE_BUY_DEL_BASKET => Merchant,
            C_MEDAL_STORE_COMMIT => C_MEDAL_STORE_COMMIT => Merchant,
            C_POINT_STORE_BUY_ADD_BASKET => C_POINT_STORE_BUY_ADD_BASKET => Merchant,
            C_POINT_STORE_BUY_DEL_BASKET => C_POINT_STORE_BUY_DEL_BASKET => Merchant,
            C_POINT_STORE_COMMIT => C_POINT_STORE_COMMIT => Merchant,
            C_VIEW_BATTLEFIELD_STORE => C_VIEW_BATTLEFIELD_STORE => Merchant,
            C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET => C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET => Merchant,
            C_BATTLE_FIELD_POINT_STORE_BUY_DEL_BASKET => C_BATTLE_FIELD_POINT_STORE_BUY_DEL_BASKET => Merchant,
            C_BATTLE_FIELD_POINT_STORE_COMMIT => C_BATTLE_FIELD_POINT_STORE_COMMIT => Merchant,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Broker,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Broker,
            C_REPLY_THROUGH_ARBITER_CONTRACT => C_REPLY_THROUGH_ARBITER_CONTRACT => Broker,
            C_TRADE_BROKER_CLOSE => C_TRADE_BROKER_CLOSE => Broker,
            C_TRADE_BROKER_SUGGEST_DEAL => C_TRADE_BROKER_SUGGEST_DEAL => Broker,
            C_TRADE_BROKER_REJECT_SUGGEST => C_TRADE_BROKER_REJECT_SUGGEST => Broker,
            C_TRADE_BROKER_DEAL_PRICE_UPDATE => C_TRADE_BROKER_DEAL_PRICE_UPDATE => Broker,
            C_TRADE_BROKER_DEAL_CONFIRM => C_TRADE_BROKER_DEAL_CONFIRM => Broker,
            C_TRADE_BROKER_HIGHEST_ITEM_LEVEL => C_TRADE_BROKER_HIGHEST_ITEM_LEVEL => Broker,
            C_TRADE_BROKER_INPUT_PRICE => C_TRADE_BROKER_INPUT_PRICE => Broker,
            C_TRADE_BROKER_REGISTER_ITEM => C_TRADE_BROKER_REGISTER_ITEM => Broker,
            C_TRADE_BROKER_UNREGISTER_ITEM => C_TRADE_BROKER_UNREGISTER_ITEM => Broker,
            C_TRADE_BROKER_WAITING_ITEM_LIST_NEW => C_TRADE_BROKER_WAITING_ITEM_LIST_NEW => Broker,
            C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE => C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE => Broker,
            C_TRADE_BROKER_WAITING_ITEM_LIST_SORT => C_TRADE_BROKER_WAITING_ITEM_LIST_SORT => Broker,
            C_TRADE_BROKER_BUY_IT_NOW => C_TRADE_BROKER_BUY_IT_NOW => Broker,
            C_TRADE_BROKER_SOLD_ITEM_LIST => C_TRADE_BROKER_SOLD_ITEM_LIST => Broker,
            C_TRADE_BROKER_BOUGHT_ITEM_LIST => C_TRADE_BROKER_BOUGHT_ITEM_LIST => Broker,
            C_TRADE_BROKER_CALC_SOLD_ITEM => C_TRADE_BROKER_CALC_SOLD_ITEM => Broker,
            C_TRADE_BROKER_CALC_BOUGHT_ITEM => C_TRADE_BROKER_CALC_BOUGHT_ITEM => Broker,
            C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW => C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW => Broker,
            C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE => C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE => Broker,
            C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT => C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT => Broker,
            C_TRADE_BROKER_REGISTERED_ITEM_LIST => C_TRADE_BROKER_REGISTERED_ITEM_LIST => Broker,
            C_SHOW_ITEMLIST => C_SHOW_ITEMLIST => Inventory,
            C_SHOW_ITEM_TOOLTIP_EX => C_SHOW_ITEM_TOOLTIP_EX => Inventory,
            C_REQUEST_NONDB_ITEM_INFO => C_REQUEST_NONDB_ITEM_INFO => Inventory,
            C_REQUEST_USER_ITEMLEVEL_INFO => C_REQUEST_USER_ITEMLEVEL_INFO => Inventory,
            C_USE_ITEM => C_USE_ITEM => Inventory,
            C_UNEQUIP_ITEM => C_UNEQUIP_ITEM => Inventory,
            C_MOVE_ITEM => C_MOVE_ITEM => Inventory,
            C_DEL_ITEM => C_DEL_ITEM => Inventory,
            C_CHANGE_EQUIP_PRESET => C_CHANGE_EQUIP_PRESET => Inventory,
            C_CHANGE_POCKET_NAME => C_CHANGE_POCKET_NAME => Inventory,
            C_SET_INVEN_POCKET_GET_FILTER => C_SET_INVEN_POCKET_GET_FILTER => Inventory,
            C_APPLY_INVEN_POCKET_SORT => C_APPLY_INVEN_POCKET_SORT => Inventory,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Warehouse,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Warehouse,
            C_VIEW_WARE => C_VIEW_WARE => Warehouse,
            C_PUT_WARE_ITEM => C_PUT_WARE_ITEM => Warehouse,
            C_GET_WARE_ITEM => C_GET_WARE_ITEM => Warehouse,
            C_MOVE_WARE_POS => C_MOVE_WARE_POS => Warehouse, // coverage: partial
            C_WAREHOUSE_AUTO_SORT => C_WAREHOUSE_AUTO_SORT => Warehouse, // coverage: partial
            C_CANCEL_QUEST => C_CANCEL_QUEST => Journal,
            C_JUMP_QUEST => C_JUMP_QUEST => Journal,
            C_REQUEST_QUEST_BACKUP_ITEM => C_REQUEST_QUEST_BACKUP_ITEM => Journal,
            C_TOGGLE_TASK_INFO_WINDOW => C_TOGGLE_TASK_INFO_WINDOW => Journal,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Journal,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Journal,
            C_SKILL_LEARN_REQUEST => C_SKILL_LEARN_REQUEST => Journal,
            C_REQUEST_SHARE_QUEST => C_REQUEST_SHARE_QUEST => Journal,
            C_ANS_QUEST_SHARE => C_ANS_QUEST_SHARE => Journal,
            C_CREST_APPLY => C_CREST_APPLY => Services,
            C_CREST_APPLY_LIST => C_CREST_APPLY_LIST => Services,
            C_CREST_DISAPPLY_ALL => C_CREST_DISAPPLY_ALL => Services,
            C_LIST_PARCEL => C_LIST_PARCEL => Mail,
            C_FINDNAME => C_FINDNAME => Mail,
            C_SHOW_PARCEL_MESSAGE => C_SHOW_PARCEL_MESSAGE => Mail,
            C_RECV_PARCEL => C_RECV_PARCEL => Mail,
            C_DELETE_PARCEL => C_DELETE_PARCEL => Mail,
            C_REQUEST_COUPON_LIST => C_REQUEST_COUPON_LIST => Services,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Travel,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Travel,
            C_REQUEST_RET_VILLAGE_INFO => C_REQUEST_RET_VILLAGE_INFO => Travel,
            C_TELEPORT_TO_VILLAGE => C_TELEPORT_TO_VILLAGE => Travel,
            C_TELEPORT_TO_CAMP => C_TELEPORT_TO_CAMP => Travel,
            C_RIDE_PEGASUS => C_RIDE_PEGASUS => Travel,
            C_MAIN_MENU_COMMAND_EXEC => C_MAIN_MENU_COMMAND_EXEC => Travel,
            C_ADD_TELEPORT_TO_POS_LIST => C_ADD_TELEPORT_TO_POS_LIST => Services,
            C_RENAME_TELEPORT_TO_POS_LIST => C_RENAME_TELEPORT_TO_POS_LIST => Services,
            C_PLAY_TIME => C_PLAY_TIME => Services,
            C_DELETE_TELEPORT_TO_POS_LIST => C_DELETE_TELEPORT_TO_POS_LIST => Services,
            C_TELEPORT_TO_POS => C_TELEPORT_TO_POS => Services,
            C_REPLY_TELEPORT => C_REPLY_TELEPORT => Services,
            C_DUNGEON_COOL_TIME_LIST => C_DUNGEON_COOL_TIME_LIST => Services,
            C_RESET_ALL_DUNGEON => C_RESET_ALL_DUNGEON => Services,
            C_VOTE_RESET_ALL_DUNGEON => C_VOTE_RESET_ALL_DUNGEON => Party,
            C_DUNGEON_CLEAR_COUNT_LIST => C_DUNGEON_CLEAR_COUNT_LIST => Services,
            C_GET_IN_SHUTTLE => C_GET_IN_SHUTTLE => Interactions,
            C_SPAWN_BUILD_OBJECT => C_SPAWN_BUILD_OBJECT => Interactions,
            C_REQUEST_USER_PAPERDOLL_INFO => C_REQUEST_USER_PAPERDOLL_INFO => Interactions,
            C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID => C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID => Interactions,
            C_DESPAWN_BUILD_OBJECT => C_DESPAWN_BUILD_OBJECT => Interactions,
            C_GET_OUT_SHUTTLE => C_GET_OUT_SHUTTLE => Interactions,
            C_USE_JUMPGEAR => C_USE_JUMPGEAR => Interactions,
            C_JUMPGEAR_LOCATION => C_JUMPGEAR_LOCATION => Interactions,
            C_ARRIVE_AT_JUMPGEAR_DESTINATION => C_ARRIVE_AT_JUMPGEAR_DESTINATION => Interactions,
            C_REQUEST_RIGHT_ITEM_LIST => RightItemsPacket => Services,
            C_EVENT_GUIDE => EventGuidePacket => Services,
            C_REQUEST_STACK_ATTENDANCE_EVENT_INFO_UPDATE => LoginRewardInfoPacket => Services,
            C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD => C_REQUEST_STACK_ATTENDANCE_EVENT_REWARD => Services,
            C_RETURN_USER_GIFT => ReturnGiftPacket => Services,
            C_REQUEST_PVE_RANKING => C_REQUEST_PVE_RANKING => Services,
            C_REQUEST_USER_PVE_RANKING => C_REQUEST_USER_PVE_RANKING => Services,
            C_REQUEST_PVP_RANKING => C_REQUEST_PVP_RANKING => Services,
            C_REQUEST_USER_PVP_RANKING => C_REQUEST_USER_PVP_RANKING => Services,
            C_AVAILABLE_EVENT_MATCHING_LIST => C_AVAILABLE_EVENT_MATCHING_LIST => Vanguard,
            C_COMPLETE_DAILY_EVENT => C_COMPLETE_DAILY_EVENT => Vanguard,
            C_COMPLETE_EXTRA_EVENT => C_COMPLETE_EXTRA_EVENT => Vanguard,
            C_SELECT_EVENT_MATCHING => C_SELECT_EVENT_MATCHING => Vanguard,
            C_CHECK_EVENT_MATCHING_LIST_CHECKBOX => C_CHECK_EVENT_MATCHING_LIST_CHECKBOX => Vanguard,
            C_REQUEST_EVENT_MATCHING_TELEPORT => C_REQUEST_EVENT_MATCHING_TELEPORT => Vanguard,
            C_EVENT_MATCHING_DUNGEON_DETAIL_INFO => C_EVENT_MATCHING_DUNGEON_DETAIL_INFO => Vanguard,
            C_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO => C_EVENT_MATCHING_BATTLEFIELD_DETAIL_INFO => Vanguard,
            C_NPCGUILD_LIST => C_NPCGUILD_LIST => Vanguard,
            C_REQUEST_REPUTATION_STORE_TELEPORT => C_REQUEST_REPUTATION_STORE_TELEPORT => Vanguard,
            C_REQUEST_ONGOING_FIELD_EVENT_LIST => C_REQUEST_ONGOING_FIELD_EVENT_LIST => Guardian,
            C_TRY_TELEPORT_FIELD_EVENT => C_TRY_TELEPORT_FIELD_EVENT => Guardian,
            C_FIELD_EVENT_BAN => C_FIELD_EVENT_BAN => Guardian,
            C_REQUEST_FIELD_POINT_REWARD => C_REQUEST_FIELD_POINT_REWARD => Guardian,
            C_TRY_NPC_INTERACTION => C_TRY_NPC_INTERACTION => Guardian,
            C_REQUEST_FLY_MOVE_INFO => C_REQUEST_FLY_MOVE_INFO => Guardian,
            C_REQUEST_ACHIEVEMENT_LIST => AchievementListPacket => Services,
            C_APPLY_TITLE => C_APPLY_TITLE => Services,
            C_SKILL_LEARN_LIST => SkillLearnListPacket => Services,
            C_CLASS_ENHANCE_SKILL_LIST => ClassEnhanceListPacket => Services, // coverage: empty
            C_SAVE_CLIENT_ACCOUNT_SETTING => C_SAVE_CLIENT_ACCOUNT_SETTING => AccountSettings,
            C_SAVE_CLIENT_USER_SETTING => C_SAVE_CLIENT_USER_SETTING => UserSettings,
            C_REQUEST_CLIENT_UI_SETTING => C_REQUEST_CLIENT_UI_SETTING => ClientOptions,
            C_SAVE_CLIENT_UI_SETTING => C_SAVE_CLIENT_UI_SETTING => ClientOptions,
            C_REQUEST_CLIENT_CHAT_OPTION_SETTING => C_REQUEST_CLIENT_CHAT_OPTION_SETTING => ClientOptions,
            C_SAVE_CLIENT_CHAT_OPTION_SETTING => C_SAVE_CLIENT_CHAT_OPTION_SETTING => ClientOptions,
            C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION => C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION => ClientOptions,
            C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION => C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION => ClientOptions,
            C_VISIT_NEW_SECTION => C_VISIT_NEW_SECTION => SectionVisit,
            C_ADD_FRIEND => C_ADD_FRIEND => Social,
            C_ACCEPT_FRIEND => C_ACCEPT_FRIEND => Social,
            C_CHANGE_FRIEND_MEMO => C_CHANGE_FRIEND_MEMO => Social,
            C_DELETE_FRIEND => C_DELETE_FRIEND => Social,
            C_UPDATE_FRIEND_INFO => UpdateFriendPacket => Social,
            C_ADD_FRIEND_GROUP => C_ADD_FRIEND_GROUP => Social,
            C_EDIT_FRIEND_GROUP => C_EDIT_FRIEND_GROUP => Social,
            C_DELETE_FRIEND_GROUP => C_DELETE_FRIEND_GROUP => Social,
            C_UPDATE_MY_DESCRIPTION => C_UPDATE_MY_DESCRIPTION => Social,
            C_CHANGE_MY_PROFILE => C_CHANGE_MY_PROFILE => Social,
            C_EDIT_BLOCKED_USER_MEMO => C_EDIT_BLOCKED_USER_MEMO => Social,
            C_CHANGE_MY_STATE => C_CHANGE_MY_STATE => Social,
            C_REQUEST_MEGAPHONE => C_REQUEST_MEGAPHONE => Social,
            C_BOARD_ITEM_LIST => C_BOARD_ITEM_LIST => Social,
            C_REQUEST_WRITE_BOARD => C_REQUEST_WRITE_BOARD => Social,
            C_WRITE_BOARD => C_WRITE_BOARD => Social,
            C_BLOCK_USER => C_BLOCK_USER => Social,
            C_REMOVE_BLOCKED_USER => C_REMOVE_BLOCKED_USER => Social,
            C_WHISPER => C_WHISPER => Social,
            C_CHAT => C_CHAT => Chat,
            C_LIST_CHANNEL => C_LIST_CHANNEL => Channels,
            C_ASK_INTERACTIVE => C_ASK_INTERACTIVE => NameCards,
            C_ASK_INTERACTIVE_BY_DBID => C_ASK_INTERACTIVE_BY_DBID => NameCards,
            C_USER_AIM => C_USER_AIM => Interactions,
            C_SELECT_CHANNEL => C_SELECT_CHANNEL => Channels,
            C_CANCEL_SELECT_CHANNEL => C_CANCEL_SELECT_CHANNEL => Channels,
            C_CREATE_PRIVATE_CHANNEL => C_CREATE_PRIVATE_CHANNEL => Channels,
            C_EDIT_PRIVATE_CHANNEL => C_EDIT_PRIVATE_CHANNEL => Channels,
            C_JOIN_PRIVATE_CHANNEL => C_JOIN_PRIVATE_CHANNEL => Channels,
            C_LEAVE_PRIVATE_CHANNEL => C_LEAVE_PRIVATE_CHANNEL => Channels,
            C_CHANGE_CHANNEL_PASSWORD => C_CHANGE_CHANNEL_PASSWORD => Channels,
            C_KICK_CHANNEL_MEMBER => C_KICK_CHANNEL_MEMBER => Channels,
            C_REUQUEST_JOINED_CHANNEL_LIST => C_REUQUEST_JOINED_CHANNEL_LIST => Channels,
            C_REQUEST_PRIVATE_CHANNEL_INFO => C_REQUEST_PRIVATE_CHANNEL_INFO => Channels,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Trade,
            C_ACCEPT_CONTRACT => C_ACCEPT_CONTRACT => Trade,
            C_REJECT_CONTRACT => C_REJECT_CONTRACT => Trade,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Trade,
            C_ADD_TRADE_BAG => C_ADD_TRADE_BAG => Trade,
            C_TRADE_BAG_DONE => C_TRADE_BAG_DONE => Trade,
            C_TRADE_BAG_CLOSE => C_TRADE_BAG_CLOSE => Trade,
            C_SHOW_TRADE_LOG => C_SHOW_TRADE_LOG => Trade,
            C_SHOW_TRADE_ITEM => C_SHOW_TRADE_ITEM => Trade,
            C_REQUEST_SERVANT_INFO_LIST => C_REQUEST_SERVANT_INFO_LIST => Companions,
            C_REQUEST_SPAWN_SERVANT => C_REQUEST_SPAWN_SERVANT => Companions,
            C_REQUEST_DESPAWN_SERVANT => C_REQUEST_DESPAWN_SERVANT => Companions,
            C_SERVANT_ABILITY => C_SERVANT_ABILITY => Companions,
            C_REQUEST_ACTIVE_SERVANT_ENERGY => C_REQUEST_ACTIVE_SERVANT_ENERGY => Companions,
            C_USE_SERVANT_FEED_ITEM => C_USE_SERVANT_FEED_ITEM => Companions,
            C_CHANGE_SERVANT_NAME => C_CHANGE_SERVANT_NAME => Companions,
            C_REQUEST_SERVANT_AUTO_FEED_INFO => C_REQUEST_SERVANT_AUTO_FEED_INFO => Companions,
            C_CONFIRM_SERVANT_AUTO_FEED_INFO => C_CONFIRM_SERVANT_AUTO_FEED_INFO => Companions,
            C_REQUEST_SERVANT_AUTO_POTION_INFO => C_REQUEST_SERVANT_AUTO_POTION_INFO => Companions,
            C_CONFIRM_SERVANT_AUTO_POTION_INFO => C_CONFIRM_SERVANT_AUTO_POTION_INFO => Companions,
            C_DELETE_SERVANT => C_DELETE_SERVANT => Companions,
            C_EQUIP_SERVANT_ITEM => C_EQUIP_SERVANT_ITEM => Companions,
            C_UNEQUIP_SERVANT_ITEM => C_UNEQUIP_SERVANT_ITEM => Companions,
            C_REQUEST_CHANGE_LOOKS_SERVANT => C_REQUEST_CHANGE_LOOKS_SERVANT => Companions,
            C_CHANGE_LOOKS_SERVANT => C_CHANGE_LOOKS_SERVANT => Companions,
            C_REQUEST_SERVANT_ADVENTURE_LIST => C_REQUEST_SERVANT_ADVENTURE_LIST => Companions,
            C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE => C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE => Companions,
            C_REQUEST_SERVANT_CANCEL_ADVENTURE => C_REQUEST_SERVANT_CANCEL_ADVENTURE => Companions,
            C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME => C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME => Companions,
            C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD => C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD => Companions,
            C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID => C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID => Companions,
            C_REQUEST_SERVANT_LEVEL_UP => C_REQUEST_SERVANT_LEVEL_UP => Companions,
            C_REQUEST_SERVANT_EVOLUTION => C_REQUEST_SERVANT_EVOLUTION => Companions,
            C_REQUEST_SERVANT_COMPOSE => C_REQUEST_SERVANT_COMPOSE => Companions,
            C_REQUEST_ABILITY_TRANSFER => C_REQUEST_ABILITY_TRANSFER => Companions,
            C_DELETE_SERVANT_ABILITY => C_DELETE_SERVANT_ABILITY => Companions,
            C_CHANGE_SERVANT_CONDITIONAL_SKILL => C_CHANGE_SERVANT_CONDITIONAL_SKILL => Companions,
            C_PET_LEVEL_UP_ITEM_ADD_TO_LIST => C_PET_LEVEL_UP_ITEM_ADD_TO_LIST => Companions,
            C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST => C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST => Companions,
            C_REQUEST_PET_CONSUME_EXP_ITEM => C_REQUEST_PET_CONSUME_EXP_ITEM => Companions,
            C_REQUEST_USABLE_CHARACTER_NAME => C_REQUEST_USABLE_CHARACTER_NAME => Looks,
            C_REQUEST_CHANGE_CHARACTER_NAME => C_REQUEST_CHANGE_CHARACTER_NAME => Looks,
            C_ITEM_COLORING_ADD_ITEM => C_ITEM_COLORING_ADD_ITEM => Looks,
            C_ITEM_COLORING_REMOVE_ITEM => C_ITEM_COLORING_REMOVE_ITEM => Looks,
            C_CHANGE_ITEM_COLORING_POTION => C_CHANGE_ITEM_COLORING_POTION => Looks,
            C_REMOVE_COLORING_POTION => C_REMOVE_COLORING_POTION => Looks,
            C_ITEM_COLORING_SET_COLOR => C_ITEM_COLORING_SET_COLOR => Looks,
            C_REQUEST_ITEM_COLORING_VALUE => C_REQUEST_ITEM_COLORING_VALUE => Looks,
            C_CANCEL_PREPARE_CHANGE_USER_APPEARANCE => C_CANCEL_PREPARE_CHANGE_USER_APPEARANCE => Looks,
            C_COMMIT_CHANGE_USER_APPEARANCE => C_COMMIT_CHANGE_USER_APPEARANCE => Looks,
            C_CANCEL_CHANGE_USER_APPEARANCE => C_CANCEL_CHANGE_USER_APPEARANCE => Looks,
            C_CHANGE_LOOKS_PREMIUM_TRY => C_CHANGE_LOOKS_PREMIUM_TRY => Looks,
            C_COMMIT_FACE_BONE_DATA => C_COMMIT_FACE_BONE_DATA => Looks,
            C_REQUEST_ACCESSORY_COST_INFO => C_REQUEST_ACCESSORY_COST_INFO => Looks,
            C_COMMIT_ACCESSORY_TRANSFORM => C_COMMIT_ACCESSORY_TRANSFORM => Looks,
            C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST => C_VIEW_INTER_PARTY_MATCH_DUNGEON_LIST => Matching,
            C_DUNGEON_UI_OPENED => C_DUNGEON_UI_OPENED => Ignore,
            C_MATCH_ADD => C_MATCH_ADD => Matching,
            C_MATCH_DEL => C_MATCH_DEL => Matching,
            C_REPLY_INTER_PARTY_MAKE => C_REPLY_INTER_PARTY_MAKE => Matching,
            C_ENTER_DUNGEON => C_ENTER_DUNGEON => Matching,
            C_REQUEST_DUNGEON_WORK_LIST => DungeonWorkListPacket => Matching,
            C_DUNGEON_WORK_ENTER => C_DUNGEON_WORK_ENTER => Matching,
            C_DUNGEON_WORK_LEAVE => DungeonWorkLeavePacket => Matching,
            C_VIEW_DUNGEONWORK_STORE => AceShopPacket => Merchant,
            C_DUNGEON_WORK_POINT_STORE_BUY_ADD_BASKET => C_DUNGEON_WORK_POINT_STORE_BUY_ADD_BASKET => Merchant,
            C_DUNGEON_WORK_POINT_STORE_BUY_DEL_BASKET => C_DUNGEON_WORK_POINT_STORE_BUY_DEL_BASKET => Merchant,
            C_DUNGEON_WORK_POINT_STORE_COMMIT => C_DUNGEON_WORK_POINT_STORE_COMMIT => Merchant,
            C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST => C_VIEW_INTER_PARTY_MATCH_BATTLEFIELD_LIST => Matching,
            C_ENTER_BATTLE_FIELD => C_ENTER_BATTLE_FIELD => Matching,
            C_BATTLE_FIELD_BOARD_REQUEST => C_BATTLE_FIELD_BOARD_REQUEST => Matching,
            C_BATTLE_FIELD_REWARD => C_BATTLE_FIELD_REWARD => Matching,
            C_REQUEST_CONTRACT => C_REQUEST_CONTRACT => Party,
            C_REPLY_THROUGH_ARBITER_CONTRACT => C_REPLY_THROUGH_ARBITER_CONTRACT => Party,
            C_ACCEPT_CONTRACT => C_ACCEPT_CONTRACT => Party,
            C_REJECT_CONTRACT => C_REJECT_CONTRACT => Party,
            C_CANCEL_CONTRACT => C_CANCEL_CONTRACT => Party,
            C_DUEL_CANCEL => C_DUEL_CANCEL => Party,
            C_LEAVE_PARTY => C_LEAVE_PARTY => Party,
            C_CREATE_GROUP_DUEL => C_CREATE_GROUP_DUEL => Party,
            C_CHANGE_GROUP_DUEL_SETTING => C_CHANGE_GROUP_DUEL_SETTING => Party,
            C_JOIN_GROUP_DUEL => C_JOIN_GROUP_DUEL => Party,
            C_LEAVE_GROUP_DUEL => C_LEAVE_GROUP_DUEL => Party,
            C_BAN_FROM_GROUP_DUEL => C_BAN_FROM_GROUP_DUEL => Party,
            C_TOGGLE_GROUP_DUEL_READY => C_TOGGLE_GROUP_DUEL_READY => Party,
            C_TOGGLE_GROUP_DUEL_SLOT => C_TOGGLE_GROUP_DUEL_SLOT => Party,
            C_MOVE_SLOT_IN_GROUP_DUEL => C_MOVE_SLOT_IN_GROUP_DUEL => Party,
            C_GROUP_DUEL_RECORD => C_GROUP_DUEL_RECORD => Party,
            C_DISMISS_PARTY => C_DISMISS_PARTY => Party,
            C_BAN_PARTY_MEMBER => C_BAN_PARTY_MEMBER => Party,
            C_ANSWER_BANNING_PARTY_MEMBER => C_ANSWER_BANNING_PARTY_MEMBER => Party,
            C_VOTE_DISMISS_PARTY => C_VOTE_DISMISS_PARTY => Party,
            C_EXTEND_PARTY => C_EXTEND_PARTY => Party,
            C_SWAP_PARTY => C_SWAP_PARTY => Party,
            C_CHANGE_PARTY_MEMBER_AUTHORITY => C_CHANGE_PARTY_MEMBER_AUTHORITY => Party,
            C_MERGE_PARTY_TO_RAID => C_MERGE_PARTY_TO_RAID => Party,
            C_CHANGE_PARTY_MANAGER => C_CHANGE_PARTY_MANAGER => Party,
            C_CHECK_TO_READY_PARTY => C_CHECK_TO_READY_PARTY => Party,
            C_CHECK_TO_READY_PARTY_ANSWER => C_CHECK_TO_READY_PARTY_ANSWER => Party,
            C_PARTY_MARKER => C_PARTY_MARKER => Party,
            C_PARTY_LOOTING_METHOD => C_PARTY_LOOTING_METHOD => Party,
            C_PARTY_LOOTING_METHOD_VOTE => C_PARTY_LOOTING_METHOD_VOTE => Party,
            C_REGISTER_PARTY_INFO => C_REGISTER_PARTY_INFO => Party,
            C_UNREGISTER_PARTY_INFO => C_UNREGISTER_PARTY_INFO => Party,
            C_REQUEST_MY_PARTY_MATCH_INFO => C_REQUEST_MY_PARTY_MATCH_INFO => Party,
            C_REQUEST_PARTY_MATCH_LINK => C_REQUEST_PARTY_MATCH_LINK => Party,
            C_SHARE_USER_PING => C_SHARE_USER_PING => Party,
            C_REQUEST_PARTY_MATCH_INFO => C_REQUEST_PARTY_MATCH_INFO => Party,
            C_REQUEST_PARTY_MATCH_INFO_PAGE => C_REQUEST_PARTY_MATCH_INFO_PAGE => Party,
            C_PARTY_MATCH_WINDOW_CLOSED => C_PARTY_MATCH_WINDOW_CLOSED => Party,
            C_REQUEST_PARTY_INFO => C_REQUEST_PARTY_INFO => Party,
            C_APPLY_PARTY => C_APPLY_PARTY => Party,
            C_PARTY_APPLICATION_DENIED => C_PARTY_APPLICATION_DENIED => Party,
            C_TRY_ITEM_BIDDING => C_TRY_ITEM_BIDDING => Party,
            C_END_ITEM_BIDDING => C_END_ITEM_BIDDING => Party,
            C_REQUEST_DICE_THROW => C_REQUEST_DICE_THROW => Party,
            C_REQUEST_GUILD_INFO => C_REQUEST_GUILD_INFO => Guild, // coverage: partial
            C_REQUEST_GUILD_LIST => C_REQUEST_GUILD_LIST => Guild,
            C_REQUEST_GUILD_LIST_PAGE => C_REQUEST_GUILD_LIST_PAGE => Guild,
            C_SET_GUILD_JOIN_CONDITION => C_SET_GUILD_JOIN_CONDITION => Guild,
            C_REQUEST_SET_GUILD_WANTED_WRITING => C_REQUEST_SET_GUILD_WANTED_WRITING => Guild,
            C_REQUEST_GUILD_WANTED_WRITING_LIST => GuildAdvertListPacket => Guild,
            C_REQUEST_GUILD_WANTED_WRITING_LIST_PAGE => C_REQUEST_GUILD_WANTED_WRITING_LIST_PAGE => Guild,
            C_UPDATE_GUILD_LOGO => C_UPDATE_GUILD_LOGO => Guild,
            C_REQUEST_IMAGE_DATA => C_REQUEST_IMAGE_DATA => Guild,
            C_APPLY_GUILD => C_APPLY_GUILD => Guild,
            C_GUILD_APPLY_LIST => GuildApplyListPacket => Guild,
            C_GUILD_APPLY_LIST_PAGE => C_GUILD_APPLY_LIST_PAGE => Guild,
            C_ACCEPT_GUILD_APPLY => C_ACCEPT_GUILD_APPLY => Guild,
            C_OPEN_GUILD_WAR_WINDOW => GuildWarWindowPacket => Guild,
            C_VIEW_GUILD_WAR => C_VIEW_GUILD_WAR => Guild,
            C_CHECK_TO_DECLARE_GUILD_WAR => C_CHECK_TO_DECLARE_GUILD_WAR => Guild,
            C_DECLARE_GUILD_WAR => C_DECLARE_GUILD_WAR => Guild,
            C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR => C_CHECK_TO_OPPOSITE_DECLARE_GUILD_WAR => Guild,
            C_OPPOSITE_DECLARE_GUILD_WAR => C_OPPOSITE_DECLARE_GUILD_WAR => Guild,
            C_WITHDRAW_GUILD_WAR => C_WITHDRAW_GUILD_WAR => Guild,
            C_REQUEST_GUILD_WAR_PENALTY_INFO => C_REQUEST_GUILD_WAR_PENALTY_INFO => Guild,
            C_GIVE_UP_GUILD_WAR => C_GIVE_UP_GUILD_WAR => Guild,
            C_REQUEST_GUILD_PERK_LIST => GuildPerkListPacket => Guild,
            C_REQUEST_LEARN_GUILD_PERK => C_REQUEST_LEARN_GUILD_PERK => Guild,
            C_REQUEST_GUILD_INCENTIVE => C_REQUEST_GUILD_INCENTIVE => Guild,
            C_START_GUILD_SKILL => C_START_GUILD_SKILL => Guild,
            C_GET_GUILD_HISTORY => C_GET_GUILD_HISTORY => Guild,
            C_GET_GUILD_WARE_HISTORY => C_GET_GUILD_WARE_HISTORY => Guild,
            C_REQUEST_START_GUILD_QUEST => C_REQUEST_START_GUILD_QUEST => Guild,
            C_REQUEST_CANCEL_GUILD_QUEST => C_REQUEST_CANCEL_GUILD_QUEST => Guild,
            C_REQUEST_FINISH_GUILD_QUEST => C_REQUEST_FINISH_GUILD_QUEST => Guild,
            C_GET_GUILD_QUEST_WEEKLY_REWARD => C_GET_GUILD_QUEST_WEEKLY_REWARD => Guild,
            C_SHOW_GUILD_QUEST_LIST => C_SHOW_GUILD_QUEST_LIST => Guild,
            C_INVITE_USER_TO_GUILD => C_INVITE_USER_TO_GUILD => Guild,
            C_REQUEST_INVITE_GUILD_LIST => InviteGuildListPacket => Guild,
            C_REQUEST_INVITE_GUILD_LIST_PAGE => C_REQUEST_INVITE_GUILD_LIST_PAGE => Guild,
            C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD => C_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD => Guild, // coverage: partial
            C_REJECT_INVITE_USER_TO_GUILD => C_REJECT_INVITE_USER_TO_GUILD => Guild,
            C_LEAVE_GUILD => LeaveGuildPacket => Guild,
            C_DESTROY_GUILD => DestroyGuildPacket => Guild,
            C_BANISH_GUILD_MEMBER => C_BANISH_GUILD_MEMBER => Guild,
            C_CHANGE_GUILD_CHIEF => C_CHANGE_GUILD_CHIEF => Guild,
            C_CREATE_GUILDGROUP => C_CREATE_GUILDGROUP => Guild,
            C_REMOVE_GUILDGROUP => C_REMOVE_GUILDGROUP => Guild,
            C_SET_GUILDGROUP_AUTHORITY => C_SET_GUILDGROUP_AUTHORITY => Guild,
            C_CHANGE_GUILDGROUP => C_CHANGE_GUILDGROUP => Guild,
            C_REQUEST_UPDATE_ANNOUNCE => C_REQUEST_UPDATE_ANNOUNCE => Guild,
            C_EXIT => ExitPacket => System,
            C_CANCEL_EXIT => CancelExitPacket => System,
            C_CANCEL_RETURN_TO_LOBBY => CancelLobbyPacket => System,
            C_REQUEST_PLAYTIME => PlaytimePacket => System,
            C_SIMPLE_TIP_REPEAT_CHECK => C_SIMPLE_TIP_REPEAT_CHECK => System, // coverage: partial
            C_SIMPLE_TIP_DONT_REPEAT => C_SIMPLE_TIP_DONT_REPEAT => System,
            C_GET_USER_LIST => GetUserListPacket => Lobby,
            C_LOBBY_REFRESH_ACTPOINT => LobbyCoinsPacket => Lobby,
            C_CAN_CREATE_USER => CanCreateUserPacket => Lobby,
            C_CHECK_USERNAME => C_CHECK_USERNAME => Lobby,
            C_GET_USER_GUILD_LOGO => C_GET_USER_GUILD_LOGO => Lobby,
            C_STR_EVALUATE_LIST => C_STR_EVALUATE_LIST => Lobby,
            C_CREATE_USER => C_CREATE_USER => Lobby,
            C_DELETE_USER => DeleteUserPacket => Lobby,
            C_CANCEL_DELETE_USER => C_CANCEL_DELETE_USER => Lobby,
            C_CHANGE_USER_LOBBY_SLOT_ID => C_CHANGE_USER_LOBBY_SLOT_ID => Lobby,
            C_CHECK_VERSION => CheckVersionPacket => Handshake,
            C_LOGIN_ARBITER => LoginArbiterPacket => Handshake,
            C_REQUEST_GAMESTAT_PING => GameStatPingPacket => Handshake,
            C_GUARD_PK_POLICY => GuardPolicyPacket => Handshake,
            C_SERVER_TIME => ServerTimePacket => Handshake,
            // Accepted without a reply: appearance attachments, the Seren guide and the
            // boss encounter notice need no server state, and projectile hits are resolved by
            // the server's own collision checks.
            C_FACIAL_ATTACHMENT => FacialPacket => Ignore,
            C_REQUEST_SEREN_GUIDE => SerenGuidePacket => Ignore,
            C_MEET_BOSS_INFO => MeetBossPacket => Ignore,
            // Walking into a camp: no camp has to be discovered.
            C_TEL_CAMP => C_TEL_CAMP => Ignore,
            C_HIT_USER_PROJECTILE => ProjectileHitPacket => Ignore,
            // These client reports have no local consumer or response.
            C_CLIENT_LOG => ClientLogPacket => Ignore,
            C_HARDWARE_INFO => HardwareInfoPacket => Ignore,
            C_UPDATE_CONTENTS_PLAYTIME => ContentsPlaytimePacket => Ignore,
        }
    }

    /// Handler groups for an opcode in declaration order; dispatch tries them until one
    /// handles the request.
    pub fn routes(code: u16) -> impl Iterator<Item = Handler> {
        Self::entries()
            .iter()
            .filter_map(move |&(opcode, handler)| (opcode == code).then_some(handler))
    }

    pub fn route_count() -> usize {
        Self::entries().len()
    }

    pub fn validate() -> io::Result<()> {
        let entries = Self::entries();
        for (index, &(opcode, handler)) in entries.iter().enumerate() {
            if entries[index + 1..]
                .iter()
                .any(|&(next_opcode, next_handler)| {
                    next_opcode == opcode && next_handler == handler
                })
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("duplicate handler registration for opcode {opcode}"),
                ));
            }
        }
        Ok(())
    }
}
