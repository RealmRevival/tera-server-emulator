# DataCenter coverage

Run `cargo run --locked -p tera-datacenter --example datasheets -- data/extracted-115 data/game_data` from the repository root. Add `--check` to compare with this baseline. Run the separate `coverage` command for source integrity and field-level projection evidence.

Source counts walk the unpacked image. Extracted counts use the export inventory. Both include wrapper and child nodes. Records count the named element only. Projection counts use the manifest or generated array length. Loaded counts use the runtime cache reader. Dashes mean unmeasured. Test names are search leads, not execution results. Client counts are human checks by related area. Field candidates lack exact string literals in runtime_extraction and require review for indirect reads.

| Sheet | Source | Extracted | Records | Projected | Loaded | Feature | Test leads | Client | Field candidates |
|---|---:|---:|---|---:|---:|---|---|---|---:|
| (unnamed) | 2427 | 2427 | - | - | - | - | - | - | 0 |
| AIData | 130369 | 130369 | - | - | - | - | - | - | 10 |
| AIEditorHtmlHelp | 23 | 23 | - | - | - | - | - | - | 0 |
| Abnormality | 31798 | 31798 | 13117 Abnormal | 13117 | 13117 | Effects | 19 e.g. a_delayed_end_also_takes_an_abnormality_that_began_again | 0/18 | 32 |
| AbnormalityIconData | 12645 | 12645 | - | - | - | - | - | - | 1 |
| AbnormalityMarker | 10 | 10 | - | - | - | - | - | - | 0 |
| AbuseLetterList | 5905 | 5905 | - | - | - | - | - | - | 0 |
| AccCustomizeData | 4 | 4 | - | - | - | - | - | - | 1 |
| Accessory | 154342 | 154342 | - | - | - | - | - | - | 11 |
| AccessoryColorVariation | 95 | 95 | - | - | - | - | - | - | 1 |
| AccessoryNameplateHeight | 35 | 35 | - | - | - | - | - | - | 1 |
| AccessoryTransformSettingList | 133 | 133 | - | - | - | - | - | - | 3 |
| AccessoryUpHairData | 106 | 106 | - | - | - | - | - | - | 2 |
| AccountBenefit | 53 | 53 | - | - | - | - | - | - | 6 |
| AccountData | 2 | 2 | - | - | - | - | - | - | 4 |
| AccountTrait | 505 | 505 | - | - | - | - | - | - | 2 |
| AchievementGradeInfo | 103 | 103 | - | - | - | - | - | - | 3 |
| AchievementList | 9961 | 9961 | 2743 Achievement | 2743 | 2743 | Achievements | 1 e.g. configured_targets_populate_achievement_conditions | 0/2029 | 23 |
| ActPoint | 72 | 72 | - | - | - | - | - | - | 1 |
| ActionCameraData | 47 | 47 | - | - | - | - | - | - | 10 |
| ActionVolumeState | 9 | 9 | - | - | - | - | - | - | 1 |
| AddtionalUIPosSetting | 14 | 14 | - | - | - | - | - | - | 3 |
| AeroSet | 2 | 2 | - | - | - | - | - | - | 2 |
| AfterImageData | 31 | 31 | - | - | - | - | - | - | 12 |
| AgitData | 59 | 59 | - | - | - | - | - | - | 7 |
| AgitVillagerData | 16 | 16 | - | - | - | - | - | - | 2 |
| AiTemplate | 275 | 275 | - | - | - | - | - | - | 62 |
| AirReactionData | 2 | 2 | - | - | - | - | - | - | 2 |
| AnimEffectData | 1417 | 1417 | - | - | - | - | - | - | 17 |
| AnimSoundData | 125279 | 125279 | - | - | - | - | - | - | 4 |
| AnimationData | 31382 | 31382 | - | - | - | - | - | - | 9 |
| AoiStackInfo | 14 | 14 | - | - | - | - | - | - | 1 |
| ArcaneFx | 6 | 6 | - | - | - | - | - | - | 4 |
| Area | 26589 | 26589 | - | - | - | - | - | - | 28 |
| AreaList | 1981 | 1981 | - | - | - | - | - | - | 6 |
| ArtConfig | 94 | 94 | - | - | - | - | - | - | 41 |
| ArtisanCategory | 41 | 41 | - | - | - | - | - | - | 0 |
| ArtisanConfig | 50 | 50 | - | - | - | - | - | - | 7 |
| ArtisanVillager | 1 | 1 | - | - | - | - | - | - | 0 |
| AttachEffectCondition | 55 | 55 | - | - | - | - | - | - | 1 |
| AttachMeshData | 24 | 24 | - | - | - | - | - | - | 6 |
| AttachObjectData | 5 | 5 | - | - | - | - | - | - | 8 |
| AutoWorldProfile | 632 | 632 | - | - | - | - | - | - | 1 |
| AutoWorldProfileResult | 632 | 632 | - | - | - | - | - | - | 2 |
| BFHelpData | 15 | 15 | - | - | - | - | - | - | 6 |
| BGMList | 991 | 991 | - | - | - | - | - | - | 2 |
| BalloonGuide | 92 | 92 | - | - | - | - | - | - | 18 |
| BannerSetting | 44 | 44 | - | - | - | - | - | - | 6 |
| BannerStyle | 8 | 8 | - | - | - | - | - | - | 6 |
| BasicActionData | 45085 | 45085 | - | - | - | - | - | - | 43 |
| BattleFieldData | 2720 | 2720 | - | - | - | - | - | - | 117 |
| BattleInfoData | 337 | 337 | - | - | - | - | - | - | 19 |
| BattleMusicData | 1087 | 1087 | - | - | - | - | - | - | 4 |
| BattlePassExp | 427 | 427 | - | - | - | - | - | - | 1 |
| BattlePassMission | 17 | 17 | - | - | - | - | - | - | 2 |
| BeamEffectData | 16 | 16 | - | - | - | - | - | - | 13 |
| BehaviorRecorder | 71 | 71 | - | - | - | - | - | - | 8 |
| BettingData | 10 | 10 | - | - | - | - | - | - | 7 |
| BoardData | 49 | 49 | - | - | - | - | - | - | 5 |
| BookmarkData | 1288 | 1288 | - | - | - | - | - | - | 1 |
| BossGage | 523 | 523 | - | - | - | - | - | - | 6 |
| BuffSkillList | 258 | 258 | - | - | - | - | - | - | 2 |
| BuildObjectData | 7 | 7 | - | - | - | - | - | - | 4 |
| BuildObjectShape | 7 | 7 | - | - | - | - | - | - | 4 |
| BuildVersion | 1 | 1 | - | - | - | - | - | - | 1 |
| BulletData | 11 | 11 | - | - | - | - | - | - | 2 |
| BuyMenuData | 230 | 230 | - | - | - | - | - | - | 2 |
| CacheAnimSoundData | 8 | 8 | - | - | - | - | - | - | 1 |
| CacheEffectData | 210 | 210 | - | - | - | - | - | - | 1 |
| CacheNpcShapeData | 2 | 2 | - | - | - | - | - | - | 2 |
| CameraData | 272 | 272 | - | - | - | - | - | - | 25 |
| CardCollectionBookFilterData | 87 | 87 | - | - | - | - | - | - | 8 |
| CardCombineList | 170 | 170 | - | - | - | - | - | - | 2 |
| CardCompose | 1769 | 1769 | - | - | - | - | - | - | 17 |
| CardTemplateData | 2082 | 2082 | - | - | - | - | - | - | 5 |
| ChainData | 4 | 4 | - | - | - | - | - | - | 14 |
| ChangeColorData | 67 | 67 | - | - | - | - | - | - | 3 |
| ChangeColorListData | 40 | 40 | - | - | - | - | - | - | 4 |
| ChangeEnchantFx | 170 | 170 | - | - | - | - | - | - | 3 |
| ChangeLookData | 16465 | 16465 | - | - | - | - | - | - | 3 |
| ChangeShortCutIcon | 42 | 42 | - | - | - | - | - | - | 2 |
| ChangeableLevel | 67 | 67 | - | - | - | - | - | - | 3 |
| CharmIconData | 76 | 76 | - | - | - | - | - | - | 2 |
| ChatClientConfigData | 71 | 71 | - | - | - | - | - | - | 20 |
| CheckPackageSizeData_Deployed | 54 | 54 | - | - | - | - | - | - | 2 |
| CityWarList | 6 | 6 | - | - | - | - | - | - | 2 |
| ClassEnhanceEffectList | 81 | 81 | - | - | - | - | - | - | 5 |
| ClassEnhanceList | 35 | 35 | - | - | - | - | - | - | 2 |
| ClassExceptionData | 11 | 11 | - | - | - | - | - | - | 5 |
| ClassInfo | 82 | 82 | - | - | - | - | - | - | 8 |
| ClimbingTerritory | 1066 | 1066 | - | - | - | - | - | - | 5 |
| CoherentGTWeb | 24 | 24 | - | - | - | - | - | - | 5 |
| CollectionBook | 34 | 34 | - | - | - | - | - | - | 8 |
| CollectionCommonData | 8 | 8 | - | - | - | - | - | - | 10 |
| CollectionSkill | 26 | 26 | - | - | - | - | - | - | 6 |
| Collections | 223 | 223 | - | - | - | - | - | - | 11 |
| CombatDesign | 4 | 4 | - | - | - | - | - | - | 8 |
| CompetitionDungeon | 15 | 15 | - | - | - | - | - | - | 1 |
| ConfigLetterList | 113 | 113 | - | - | - | - | - | - | 0 |
| ContinentCacheData | 14501 | 14501 | - | - | - | - | - | - | 0 |
| ContinentData | 814 | 814 | - | - | - | - | - | - | 3 |
| CreateCharData | 22 | 22 | - | - | - | - | - | - | 5 |
| CreditsData | 343 | 343 | - | - | - | - | - | - | 2 |
| CrestCostData | 81 | 81 | - | - | - | - | - | - | 1 |
| CrestData | 1088 | 1088 | 1087 CrestItem | 1087 | 1087 | Glyphs | - | 0/1087 | 3 |
| CrestIconData | 1089 | 1089 | - | - | - | - | - | - | 2 |
| CustomExItem | 380 | 380 | - | - | - | - | - | - | 7 |
| CustomizeIconData | 2424 | 2424 | - | - | - | - | - | - | 1 |
| CustomizeKeyData | 136 | 136 | - | - | - | - | - | - | 3 |
| CustomizePadButtonData | 50 | 50 | - | - | - | - | - | - | 3 |
| CustomizingItems | 1031 | 1031 | - | - | - | - | - | - | 1 |
| DailyPlayGuideQuest | 2828 | 2828 | - | - | - | - | - | - | 20 |
| DailyQuest | 2 | 2 | - | - | - | - | - | - | 1 |
| DamageMeterAbnormal | 3 | 3 | - | - | - | - | - | - | 0 |
| DarkRiftData | 12 | 12 | - | - | - | - | - | - | 5 |
| DarkRiftDisplayConfig | 8 | 8 | - | - | - | - | - | - | 31 |
| DarkRiftNpcData | 23 | 23 | - | - | - | - | - | - | 4 |
| DarkRiftReward | 13 | 13 | - | - | - | - | - | - | 2 |
| Data | 297 | 297 | - | - | - | - | - | - | 3 |
| DecoUI | 12 | 12 | - | - | - | - | - | - | 5 |
| DecompositionData | 3195 | 3195 | - | - | - | - | - | - | 1 |
| DefaultShortcutData | 1963 | 1963 | - | - | - | - | - | - | 3 |
| DefaultSkillSet | 100 | 100 | - | - | - | - | - | - | 1 |
| DeliveryMenuList | 233 | 233 | - | - | - | - | - | - | 1 |
| DesignConfig | 5 | 5 | - | - | - | - | - | - | 7 |
| DialogImages | 1 | 1 | - | - | - | - | - | - | 0 |
| DirectionalWeakPointEffectData | 11 | 11 | - | - | - | - | - | - | 1 |
| DropItemMesh | 17 | 17 | - | - | - | - | - | - | 10 |
| DualOptionData | 1 | 1 | - | - | - | - | - | - | 3 |
| Dungeon | 102481 | 102481 | - | - | - | - | - | - | 14 |
| DungeonConstraint | 195 | 195 | - | - | - | - | - | - | 1 |
| DungeonMatching | 64 | 64 | - | - | - | - | - | - | 6 |
| DungeonRank | 14 | 14 | - | - | - | - | - | - | 1 |
| DungeonRankCompensation | 18 | 18 | - | - | - | - | - | - | 0 |
| DungeonRecommend | 2107 | 2107 | - | - | - | - | - | - | 2 |
| DungeonResonance | 288 | 288 | - | - | - | - | - | - | 9 |
| DungeonResonanceBonusCompensationList | 530 | 530 | - | - | - | - | - | - | 1 |
| DungeonResonanceEventPreset | 26 | 26 | - | - | - | - | - | - | 1 |
| DungeonResonanceImprintInfo | 122 | 122 | - | - | - | - | - | - | 2 |
| DungeonResonanceStatPreset | 271 | 271 | - | - | - | - | - | - | 0 |
| DungeonRetry | 91 | 91 | - | - | - | - | - | - | 2 |
| DungeonSoundData | 199 | 199 | - | - | - | - | - | - | 2 |
| DungeonWorkData | 69 | 69 | - | - | - | - | - | - | 14 |
| DynamicGeoData | 678 | 678 | - | - | - | - | - | - | 4 |
| EffectData | 4776 | 4776 | - | - | - | - | - | - | 27 |
| EffectOptimizeData | 2107 | 2107 | - | - | - | - | - | - | 3 |
| EffectSoundData | 622 | 622 | - | - | - | - | - | - | 4 |
| ElectionGroupData | 1 | 1 | - | - | - | - | - | - | 0 |
| EmitterSound | 16 | 16 | - | - | - | - | - | - | 3 |
| EmoticonData | 37 | 37 | - | - | - | - | - | - | 3 |
| EnchantData | 2271 | 2271 | - | - | - | - | - | - | 10 |
| EnchantEquipmentBalance | 4 | 4 | - | - | - | - | - | - | 2 |
| EnchantFx | 45095 | 45095 | - | - | - | - | - | - | 13 |
| EnchantPopup | 46 | 46 | - | - | - | - | - | - | 7 |
| EnchantRecommendation | 65 | 65 | - | - | - | - | - | - | 8 |
| EnchantRenewal | 57 | 57 | - | - | - | - | - | - | 1 |
| EnvCaseData | 313 | 313 | - | - | - | - | - | - | 18 |
| EnvCaseEffectData | 3279 | 3279 | - | - | - | - | - | - | 13 |
| EnvLoadStatValidationList | 15 | 15 | - | - | - | - | - | - | 0 |
| EpData | 29 | 29 | - | - | - | - | - | - | 11 |
| EpExp | 1002 | 1002 | - | - | - | - | - | - | 0 |
| EpIconData | 426 | 426 | - | - | - | - | - | - | 3 |
| EpPerk | 68916 | 68916 | - | - | 399 | - | - | - | 5 |
| EquipmentData | 9910 | 9910 | - | - | - | - | - | - | 7 |
| EquipmentEnchantData | 5986 | 5986 | - | - | - | - | - | - | 0 |
| EquipmentEnchantScroll | 7881 | 7881 | - | - | - | - | - | - | 0 |
| EquipmentEnchantSubItem | 204 | 204 | - | - | - | - | - | - | 1 |
| EquipmentEvolutionData | 14398 | 14398 | - | - | - | - | - | - | 6 |
| EquipmentExpData | 42 | 42 | - | - | - | - | - | - | 2 |
| EquipmentInheritanceData | 482 | 482 | - | - | - | - | - | - | 6 |
| EquipmentLookInfoData | 4763 | 4763 | - | - | - | - | - | - | 22 |
| EquipmentSetData | 74 | 74 | - | - | - | - | - | - | 3 |
| EquipmentSetEffectData | 50 | 50 | - | - | - | - | - | - | 4 |
| EventDialog | 194 | 194 | - | - | - | - | - | - | 4 |
| EventMatching | 1539 | 1539 | - | - | 171 | - | - | - | 30 |
| EventSystem | 8 | 8 | - | - | - | - | - | - | 3 |
| FatigueConfig | 2 | 2 | - | - | - | - | - | - | 1 |
| FestivalSeason | 15 | 15 | - | - | - | - | - | - | 2 |
| Field | 218 | 218 | - | - | - | - | - | - | 22 |
| FieldEvent | 24 | 24 | - | - | - | - | - | - | 10 |
| FishingData | 42 | 42 | - | - | - | - | - | - | 29 |
| FishingResourceData | 22 | 22 | - | - | - | - | - | - | 13 |
| FlagItemData | 358 | 358 | - | - | - | - | - | - | 0 |
| FloatingCastle | 80 | 80 | - | - | - | - | - | - | 11 |
| FloatingCastlePartsData | 1 | 1 | - | - | - | - | - | - | 0 |
| FloatingCastlePartsItem | 54 | 54 | - | - | - | - | - | - | 4 |
| FloatingCastleSetEffectList | 43 | 43 | - | - | - | - | - | - | 5 |
| FloatingCastleSetParts | 9 | 9 | - | - | - | - | - | - | 2 |
| FloatingCastleShape | 73 | 73 | - | - | - | - | - | - | 20 |
| FluidInfluence | 5 | 5 | - | - | - | - | - | - | 18 |
| FlyObjectData | 879 | 879 | - | - | - | - | - | - | 4 |
| FlyingData | 16 | 16 | - | - | - | - | - | - | 31 |
| FontSwapList | 11 | 11 | - | - | - | - | - | - | 2 |
| FootStepSound | 314 | 314 | - | - | - | - | - | - | 15 |
| ForbiddenNameList | 133 | 133 | - | - | - | - | - | - | 0 |
| Friendship | 10 | 10 | - | - | - | - | - | - | 3 |
| Gacha | 114873 | 114873 | - | - | - | - | - | - | 3 |
| GambeItemData | 67 | 67 | - | - | - | - | - | - | 1 |
| GambleBoxData | 6 | 6 | - | - | - | - | - | - | 6 |
| GiveParcelData | 33 | 33 | - | - | - | - | - | - | 0 |
| GmEvent | 10 | 10 | - | - | - | - | - | - | 20 |
| GroundBoostData | 2 | 2 | - | - | - | - | - | - | 10 |
| GuardData | 155 | 155 | - | - | - | - | - | - | 0 |
| GuideEffect | 358 | 358 | - | - | - | - | - | - | 6 |
| GuildCallData | 28 | 28 | - | - | - | - | - | - | 4 |
| GuildCoOpDungeon | 5 | 5 | - | - | - | - | - | - | 6 |
| GuildCoOpDungeonEventPreset | 2 | 2 | - | - | - | - | - | - | 0 |
| GuildCoOpDungeonStatPreset | 6 | 6 | - | - | - | - | - | - | 0 |
| GuildConfig | 333 | 333 | - | - | - | - | - | - | 8 |
| GuildEmblem | 5 | 5 | - | - | - | - | - | - | 1 |
| GuildQuest | 51 | 51 | - | - | - | - | - | - | 3 |
| GuildQuestconfig | 24 | 24 | - | - | - | - | - | - | 6 |
| GuildSearchData | 8 | 8 | - | - | - | - | - | - | 2 |
| HardModeList | 279 | 279 | - | - | - | - | - | - | 3 |
| HelpData | 159 | 159 | - | - | - | - | - | - | 4 |
| HeroAttachEffectData | 15 | 15 | - | - | - | - | - | - | 19 |
| HeroBasicActionData | 1292 | 1292 | - | - | - | - | - | - | 39 |
| HeroData | 659 | 659 | - | - | - | - | - | - | 31 |
| HeroIKControl | 331 | 331 | - | - | - | - | - | - | 33 |
| HeroIdleMotionData | 22 | 22 | - | - | - | - | - | - | 5 |
| HeroShape | 69 | 69 | - | - | - | - | - | - | 29 |
| HeroSkillIconData | 499 | 499 | - | - | - | - | - | - | 1 |
| HeroSkinData | 69 | 69 | - | - | - | - | - | - | 3 |
| HeroWorldData | 1031 | 1031 | - | - | - | - | - | - | 12 |
| HighwaySound | 2 | 2 | - | - | - | - | - | - | 3 |
| HitRangeAutoGrouping | 1 | 1 | - | - | - | - | - | - | 1 |
| HitRangeDecalDefine | 18 | 18 | - | - | - | - | - | - | 3 |
| HitSoundData | 70 | 70 | - | - | - | - | - | - | 3 |
| HpGaugeColorSetting | 7 | 7 | - | - | - | - | - | - | 3 |
| HuntingZoneAreaList | 1565 | 1565 | - | - | - | - | - | - | 1 |
| HuntingZoneRelationList | 108 | 108 | - | - | - | - | - | - | 1 |
| IconList | 43 | 43 | - | - | - | - | - | - | 3 |
| ImageSheet_Item | 7 | 7 | - | - | - | - | - | - | 1 |
| InGameQuestion | 1 | 1 | - | - | - | - | - | - | 0 |
| InGameStore | 23 | 23 | - | - | - | - | - | - | 9 |
| IngameManager | 10 | 10 | - | - | - | - | - | - | 0 |
| InputRestrictionData | 266 | 266 | - | - | - | - | - | - | 14 |
| InventoryExpansionCost | 31 | 31 | - | - | - | - | - | - | 1 |
| InventoryFilter | 20 | 20 | - | - | - | - | - | - | 4 |
| InventoryInfo | 4 | 4 | - | - | - | - | - | - | 7 |
| InviteFriend | 43 | 43 | - | - | - | - | - | - | 5 |
| ItemConversion | 53649 | 53649 | - | - | - | - | - | - | 5 |
| ItemData | 123930 | 123930 | 123909 Item | 123879 | 123879 | Item categories | 5 e.g. a_new_party_shares_in_turn_and_rolls_for_uncommon_items | 0/18 | 65 |
| ItemDecompositionData | 10 | 10 | - | - | - | - | - | - | 1 |
| ItemEquipRestriction | 2772 | 2772 | - | - | - | - | - | - | 4 |
| ItemExtractRecipe | 61 | 61 | - | - | - | - | - | - | 0 |
| ItemFilterInfo | 8 | 8 | - | - | - | - | - | - | 0 |
| ItemIconData | 11 | 11 | - | - | - | - | - | - | 1 |
| ItemMixData | 5664 | 5664 | - | - | - | - | - | - | 0 |
| ItemName | 6 | 6 | - | - | - | - | - | - | 1 |
| ItemProduceRecipe | 1207 | 1207 | - | - | - | - | - | - | 1 |
| ItemSellList | 18083 | 18083 | - | - | - | - | - | - | 1 |
| ItemSorting | 68 | 68 | - | - | - | - | - | - | 0 |
| ItemToolTip | 105 | 105 | - | - | - | - | - | - | 2 |
| JumpGearData | 538 | 538 | - | - | - | - | - | - | 6 |
| JumpGearEffectData | 71 | 71 | - | - | - | - | - | - | 23 |
| KeyGuide | 214 | 214 | - | - | - | - | - | - | 10 |
| KeyMap | 141 | 141 | - | - | - | - | - | - | 9 |
| KeyMapLocalized | 129 | 129 | - | - | - | - | - | - | 3 |
| Leaderboards | 22 | 22 | - | - | - | - | - | - | 7 |
| LimitedDrop | 1 | 1 | - | - | - | - | - | - | 0 |
| LoadUI | 273 | 273 | - | - | - | - | - | - | 10 |
| LoadingImageData | 1051 | 1051 | - | - | - | - | - | - | 3 |
| LobbyBGMList | 15 | 15 | - | - | - | - | - | - | 2 |
| LobbyData | 132 | 132 | - | - | - | - | - | - | 38 |
| LobbyPCSelection | 149 | 149 | - | - | - | - | - | - | 14 |
| LobbyShape | 143 | 143 | - | - | - | - | - | - | 18 |
| LordAchievementList | 46 | 46 | - | - | - | - | - | - | 0 |
| LowShape | 17 | 17 | - | - | - | - | - | - | 3 |
| MagneticData | 159 | 159 | - | - | - | - | - | - | 33 |
| MainMenu | 55 | 55 | - | - | - | - | - | - | 5 |
| MapDefineData | 2404 | 2404 | - | - | - | - | - | - | 22 |
| MapEffectData | 1 | 1 | - | - | - | - | - | - | 0 |
| MapMarkerInfo | 8 | 8 | - | - | - | - | - | - | 3 |
| MarkerColorSetting | 7 | 7 | - | - | - | - | - | - | 3 |
| Masstiges | 1 | 1 | - | - | - | - | - | - | 3 |
| MatParamData | 45 | 45 | - | - | - | - | - | - | 0 |
| MatchRole | 111 | 111 | - | - | - | - | - | - | 0 |
| MaterialEnchantData | 5066 | 5066 | - | - | - | - | - | - | 0 |
| MaterialRepairData | 379 | 379 | - | - | - | - | - | - | 1 |
| MedalItemSmallIconData | 278 | 278 | - | - | - | - | - | - | 1 |
| MenuList | 1653 | 1653 | - | - | - | - | - | - | 3 |
| MenuListFilterData | 5 | 5 | - | - | - | - | - | - | 6 |
| MenuListFilterSubTypeData | 12 | 12 | - | - | - | - | - | - | 5 |
| MiniGameRankRecorder | 85 | 85 | - | - | - | - | - | - | 2 |
| MirrorShape | 2 | 2 | - | - | - | - | - | - | 2 |
| MovieData | 419 | 419 | - | - | - | - | - | - | 4 |
| MovieDataLocalized | 1 | 1 | - | - | - | - | - | - | 1 |
| MovieScript | 1034 | 1034 | - | - | - | - | - | - | 1 |
| MythicCraftData | 1321 | 1321 | - | - | - | - | - | - | 5 |
| NamePlate | 213 | 213 | - | - | - | - | - | - | 42 |
| NeedCacheResources | 1003 | 1003 | - | - | - | - | - | - | 0 |
| NewWorldMapData | 1195 | 1195 | - | - | - | - | - | - | 11 |
| NocTanData | 23663 | 23663 | - | - | - | - | - | - | 5 |
| NocTanEffectData | 33 | 33 | - | - | - | - | - | - | 3 |
| NotifyMessageType | 17 | 17 | - | - | - | - | - | - | 4 |
| NpcArena | 17 | 17 | - | - | - | - | - | - | 1 |
| NpcAttachEffectData | 7503 | 7503 | - | - | - | - | - | - | 17 |
| NpcData | 261491 | 261491 | 25979 Template | 25979 | 25979 | NPC templates | 28 e.g. a_conversation_holds_the_npc_and_its_end_cancels_the_talking_pose | 0/16249 | 83 |
| NpcDeathEffect | 1675 | 1675 | - | - | - | - | - | - | 1 |
| NpcIKControl | 8536 | 8536 | - | - | - | - | - | - | 29 |
| NpcInteractionData | 62 | 62 | - | - | - | - | - | - | 7 |
| NpcInteractionSoundData | 9 | 9 | - | - | - | - | - | - | 1 |
| NpcMovingLightData | 24 | 24 | - | - | - | - | - | - | 2 |
| NpcPartData | 79 | 79 | - | - | - | - | - | - | 8 |
| NpcPartEffectData | 157 | 157 | - | - | - | - | - | - | 17 |
| NpcSeatData | 144 | 144 | - | - | - | - | - | - | 20 |
| NpcShaderData | 15 | 15 | - | - | - | - | - | - | 11 |
| NpcShape | 3334 | 3334 | - | - | - | - | - | - | 42 |
| NpcSoundData | 10344 | 10344 | - | - | - | - | - | - | 5 |
| NpcVoice | 350 | 350 | - | - | - | - | - | - | 1 |
| OnDeathSound | 7 | 7 | - | - | - | - | - | - | 3 |
| OptimizeOptionData | 56 | 56 | - | - | - | - | - | - | 31 |
| OptionRecommendation | 613 | 613 | - | - | - | - | - | - | 1 |
| OptionalRewardGacha | 19 | 19 | - | - | - | - | - | - | 0 |
| OverlayEffects | 26 | 26 | - | - | - | - | - | - | 5 |
| OverrideMovingAnimationData | 4 | 4 | - | - | - | - | - | - | 10 |
| PCClass | 10 | 10 | - | - | - | - | - | - | 0 |
| PCCustomizePreset | 4955 | 4955 | - | - | - | - | - | - | 23 |
| PCCustomizeRecommendation | 35817 | 35817 | - | - | - | - | - | - | 7 |
| PCDamage | 96 | 96 | - | - | - | - | - | - | 1 |
| PackageExport | 22 | 22 | - | - | - | - | - | - | 21 |
| PadButtonMap | 55 | 55 | - | - | - | - | - | - | 8 |
| PartsData | 22340 | 22340 | - | - | - | - | - | - | 24 |
| PartsNameDef | 216 | 216 | - | - | - | - | - | - | 7 |
| PartsSoundData | 10297 | 10297 | - | - | - | - | - | - | 3 |
| PartySetting | 9 | 9 | - | - | - | - | - | - | 2 |
| PassiveStatsDefine | 283 | 283 | - | - | - | - | - | - | 5 |
| Passivity | 27743 | 27743 | 27732 Passive | 21767 | 39551 | Passive effects | 10 e.g. a_passivity_answers_the_hits_its_condition_names | 0/18 | 6 |
| PassivityIconData | 7533 | 7533 | - | - | - | - | - | - | 2 |
| PcFigureDefine | 4221 | 4221 | - | - | - | - | - | - | 24 |
| PcFigureExDefine | 1105 | 1105 | - | - | - | - | - | - | 23 |
| PcFigureExTransformData | 684 | 684 | - | - | - | - | - | - | 6 |
| PegasusData | 140 | 140 | - | - | - | - | - | - | 21 |
| PegasusPaths | 277437 | 277437 | - | - | - | - | - | - | 3 |
| PegasusRiderData | 285 | 285 | - | - | - | - | - | - | 0 |
| PetAbility | 4 | 4 | - | - | - | - | - | - | 0 |
| PetData | 35 | 35 | - | - | - | - | - | - | 3 |
| PetIncubation | 3 | 3 | - | - | - | - | - | - | 2 |
| Petition | 92 | 92 | - | - | - | - | - | - | 7 |
| PickItemData | 357 | 357 | - | - | - | - | - | - | 4 |
| PixieFollowing | 21 | 21 | - | - | - | - | - | - | 19 |
| PlayTimeEvent | 15 | 15 | - | - | - | - | - | - | 2 |
| PocketGetFilterInfo | 4 | 4 | - | - | - | - | - | - | 3 |
| PoliticsData | 199 | 199 | - | - | - | - | - | - | 25 |
| PoliticsItem | 2 | 2 | - | - | - | - | - | - | 1 |
| PostProcess | 45 | 45 | - | - | - | - | - | - | 5 |
| PostProcessEffect | 28 | 28 | - | - | - | - | - | - | 4 |
| PreloadSwfList | 4 | 4 | - | - | - | - | - | - | 0 |
| PreloadUITexture | 61 | 61 | - | - | - | - | - | - | 2 |
| PremiumComposeGroup | 10432 | 10432 | - | - | - | - | - | - | 12 |
| PremiumInventoryHighlightList | 5 | 5 | - | - | - | - | - | - | 1 |
| PremiumSlot | 133 | 133 | - | - | - | - | - | - | 0 |
| PresetSlotExpend | 11 | 11 | - | - | - | - | - | - | 3 |
| PreviewSet | 96 | 96 | - | - | - | - | - | - | 14 |
| PromotionConfig | 41 | 41 | - | - | - | - | - | - | 5 |
| PvpSystem | 14 | 14 | - | - | - | - | - | - | 10 |
| Quest | 162449 | 162449 | 2591 Quest | 2591 | 2591 | Journal | 24 e.g. a_level_gives_one_request_of_each_category | 0/7572 | 0 |
| QuestCompensationData | 16855 | 16855 | - | - | - | - | - | - | 4 |
| QuestDialog | 28164 | 28164 | - | - | - | - | - | - | 1 |
| QuestFieldData | 11 | 11 | - | - | - | - | - | - | 3 |
| QuestGroupList | 674 | 674 | - | - | - | - | - | - | 1 |
| QuestJumpGroup | 3 | 3 | - | - | - | - | - | - | 2 |
| QuestTaskItemIcon | 201 | 201 | - | - | - | - | - | - | 2 |
| Questscript | 3 | 3 | - | - | - | - | - | - | 2 |
| RandomEquipmentPassivity | 2209 | 2209 | - | - | - | - | - | - | 2 |
| RandomEquipmentTemplate | 1821 | 1821 | - | - | - | - | - | - | 6 |
| RandomOptionChangeData | 5185 | 5185 | - | - | - | - | - | - | 0 |
| RankingDungeon | 3 | 3 | - | - | - | - | - | - | 0 |
| RawStoneItems | 12 | 12 | - | - | - | - | - | - | 4 |
| ReactionData | 33907 | 33907 | - | - | - | - | - | - | 28 |
| ReactionEffectData | 3481 | 3481 | - | - | - | - | - | - | 17 |
| Relax | 90 | 90 | - | - | - | - | - | - | 22 |
| ReplayMovie | 236 | 236 | - | - | - | - | - | - | 1 |
| Report | 7 | 7 | - | - | - | - | - | - | 2 |
| ReputationItem | 982 | 982 | - | - | - | - | - | - | 0 |
| ReputationSystem | 130 | 130 | - | - | - | - | - | - | 4 |
| ResourceSummary | 2059465 | 2059465 | - | - | - | - | - | - | 17 |
| RestrictionOpenList | 9 | 9 | - | - | - | - | - | - | 0 |
| RestrictionPeriodItemTrade | 5 | 5 | - | - | - | - | - | - | 0 |
| ReturnUserGuide | 15 | 15 | - | - | - | - | - | - | 5 |
| ReverbSettings | 23 | 23 | - | - | - | - | - | - | 12 |
| RewardMessageType | 18 | 18 | - | - | - | - | - | - | 0 |
| RuneConfig | 55 | 55 | - | - | - | - | - | - | 4 |
| RuneTemplateData | 82 | 82 | - | - | - | - | - | - | 0 |
| S1ActionScriptTriggers | 112 | 112 | - | - | - | - | - | - | 4 |
| S1ActionScripts | 14071 | 14071 | - | - | - | - | - | - | 45 |
| ScenarioDungeon | 10 | 10 | - | - | - | - | - | - | 8 |
| ScriptInitData | 7 | 7 | - | - | - | - | - | - | 3 |
| SelectCustomizingItems | 4 | 4 | - | - | - | - | - | - | 12 |
| Seren | 80 | 80 | - | - | - | - | - | - | 14 |
| SerenException | 12 | 12 | - | - | - | - | - | - | 1 |
| ServantAdventureCompensation | 1168 | 1168 | - | - | - | - | - | - | 4 |
| ServantAdventureField | 174 | 174 | - | - | - | - | - | - | 12 |
| ServantAdventureLevelConfig | 151 | 151 | - | - | - | - | - | - | 0 |
| ServantConfig | 1587 | 1587 | - | - | - | - | - | - | 22 |
| ServantData | 1151 | 1151 | - | - | - | - | - | - | 8 |
| ServantSkill | 702 | 702 | - | - | - | - | - | - | 7 |
| ServantStorage | 19 | 19 | - | - | - | - | - | - | 3 |
| ShieldTerritory | 943 | 943 | - | - | - | - | - | - | 1 |
| ShortcutSetList | 641 | 641 | - | - | - | - | - | - | 9 |
| SituationExpressionData | 2303 | 2303 | - | - | - | - | - | - | 17 |
| SituationOptionData | 16 | 16 | - | - | - | - | - | - | 2 |
| SkillCameraEffectList | 31 | 31 | - | - | - | - | - | - | 7 |
| SkillData | 10202459 | 10202459 | 247539 Skill | 46666 | 46666 | Player skills | 25 e.g. a_box_without_a_window_waits_for_a_running_skill | 0/18 | 274 |
| SkillEffectData | 165634 | 165634 | - | - | - | - | - | - | 76 |
| SkillGetConList | 5642 | 5642 | 5632 SkillList | 2548 | 2548 | Class grants | 25 e.g. a_box_without_a_window_waits_for_a_running_skill | 0/117 | 14 |
| SkillHotKeyData | 812 | 812 | - | - | - | - | - | - | 9 |
| SkillIconData | 7311 | 7311 | - | - | - | - | - | - | 1 |
| SkillPeriod | 1304 | 1304 | - | - | - | - | - | - | 0 |
| SkillPolishingData | 9 | 9 | - | - | - | - | - | - | 16 |
| SkillPolishingEffectList | 19116 | 19116 | - | - | - | - | - | - | 0 |
| SkillPolishingEnchantScroll | 151 | 151 | - | - | - | - | - | - | 0 |
| SkillPolishingList | 2484 | 2484 | - | - | 65 | - | - | - | 3 |
| SkillSoundData | 321994 | 321994 | - | - | - | - | - | - | 7 |
| SkillToolTipChain | 73 | 73 | - | - | - | - | - | - | 1 |
| SlashCommand | 86 | 86 | - | - | - | - | - | - | 10 |
| SmartQueryData | 25 | 25 | - | - | - | - | - | - | 10 |
| SocialData | 3840 | 3840 | - | - | - | - | - | - | 15 |
| StackAttendanceEvent | 12 | 12 | - | - | - | - | - | - | 6 |
| StatueData | 140 | 140 | - | - | - | - | - | - | 5 |
| StormEffectData | 6 | 6 | - | - | - | - | - | - | 11 |
| StrSheet_Abnormality | 12816 | 12816 | - | - | - | - | - | - | 0 |
| StrSheet_AbnormalityKind | 1339 | 1339 | - | - | - | - | - | - | 0 |
| StrSheet_AccessoryTransform | 12 | 12 | - | - | - | - | - | - | 0 |
| StrSheet_AccountBenefit | 154 | 154 | - | - | - | - | - | - | 2 |
| StrSheet_Achievement | 12881 | 12881 | - | - | - | - | - | - | 0 |
| StrSheet_AchievementGradeInfo | 21 | 21 | - | - | - | - | - | - | 0 |
| StrSheet_ActPoint | 6 | 6 | - | - | - | - | - | - | 3 |
| StrSheet_ActionKey | 71 | 71 | - | - | - | - | - | - | 0 |
| StrSheet_AdminTool | 15 | 15 | - | - | - | - | - | - | 1 |
| StrSheet_Agit | 12 | 12 | - | - | - | - | - | - | 0 |
| StrSheet_Artisan | 71 | 71 | - | - | - | - | - | - | 0 |
| StrSheet_BFHelpData | 10 | 10 | - | - | - | - | - | - | 0 |
| StrSheet_BFInfoBoard | 89 | 89 | - | - | - | - | - | - | 1 |
| StrSheet_BalloonGuide | 43 | 43 | - | - | - | - | - | - | 0 |
| StrSheet_Banner | 22 | 22 | - | - | - | - | - | - | 0 |
| StrSheet_BattleField | 176 | 176 | - | - | - | - | - | - | 0 |
| StrSheet_BattlePassMission | 17 | 17 | - | - | - | - | - | - | 0 |
| StrSheet_Betting | 3 | 3 | - | - | - | - | - | - | 0 |
| StrSheet_Board | 18 | 18 | - | - | - | - | - | - | 0 |
| StrSheet_Bonfire | 2 | 2 | - | - | - | - | - | - | 0 |
| StrSheet_BrokerageOptionCategory | 18 | 18 | - | - | - | - | - | - | 0 |
| StrSheet_BuyMenu | 423 | 423 | - | - | - | - | - | - | 0 |
| StrSheet_Card | 584 | 584 | - | - | - | - | - | - | 2 |
| StrSheet_CardCombineList | 40 | 40 | - | - | - | - | - | - | 0 |
| StrSheet_CardCompose | 8 | 8 | - | - | - | - | - | - | 0 |
| StrSheet_CardSystem | 48 | 48 | - | - | - | - | - | - | 0 |
| StrSheet_Charm | 76 | 76 | - | - | - | - | - | - | 0 |
| StrSheet_CharmKind | 7 | 7 | - | - | - | - | - | - | 0 |
| StrSheet_Chat | 15 | 15 | - | - | - | - | - | - | 0 |
| StrSheet_ChatChannelName | 94 | 94 | - | - | - | - | - | - | 1 |
| StrSheet_CityWar | 12 | 12 | - | - | - | - | - | - | 0 |
| StrSheet_ClassEnhanceEffect | 17 | 17 | - | - | - | - | - | - | 1 |
| StrSheet_ClassInfo | 22 | 22 | - | - | - | - | - | - | 0 |
| StrSheet_CoherentGTWeb | 22 | 22 | - | - | - | - | - | - | 0 |
| StrSheet_CollectionLoc | 164 | 164 | - | - | - | - | - | - | 0 |
| StrSheet_Collections | 226 | 226 | - | - | - | - | - | - | 0 |
| StrSheet_Countdown | 27 | 27 | - | - | - | - | - | - | 0 |
| StrSheet_Creature | 19718 | 19718 | - | - | - | - | - | - | 1 |
| StrSheet_Crest | 1088 | 1088 | - | - | - | - | - | - | 1 |
| StrSheet_CustomizeKeyData | 137 | 137 | - | - | - | - | - | - | 0 |
| StrSheet_CustomizePadButtonData | 50 | 50 | - | - | - | - | - | - | 0 |
| StrSheet_Customizing | 17 | 17 | - | - | - | - | - | - | 0 |
| StrSheet_DailyPlayGuideQuest | 2643 | 2643 | - | - | - | - | - | - | 0 |
| StrSheet_DamageMeter | 81 | 81 | - | - | - | - | - | - | 1 |
| StrSheet_DarkRift | 24 | 24 | - | - | - | - | - | - | 0 |
| StrSheet_Days | 16 | 16 | - | - | - | - | - | - | 0 |
| StrSheet_Dreampiece | 3 | 3 | - | - | - | - | - | - | 0 |
| StrSheet_Dungeon | 4024 | 4024 | - | - | - | - | - | - | 1 |
| StrSheet_DungeonHardModePreset | 7 | 7 | - | - | - | - | - | - | 0 |
| StrSheet_DungeonMatching | 98 | 98 | - | - | - | - | - | - | 1 |
| StrSheet_DungeonMatchingMail | 10 | 10 | - | - | - | - | - | - | 0 |
| StrSheet_DungeonRank | 61 | 61 | - | - | - | - | - | - | 3 |
| StrSheet_DungeonResonanceEventPreset | 26 | 26 | - | - | - | - | - | - | 0 |
| StrSheet_DungeonWork | 18 | 18 | - | - | - | - | - | - | 0 |
| StrSheet_EnchantPopup | 24 | 24 | - | - | - | - | - | - | 0 |
| StrSheet_EnchantRecommend | 5 | 5 | - | - | - | - | - | - | 0 |
| StrSheet_EnchantRenewal | 42 | 42 | - | - | - | - | - | - | 0 |
| StrSheet_EnchantableItem | 2 | 2 | - | - | - | - | - | - | 0 |
| StrSheet_EpPerkData | 411 | 411 | - | - | - | - | - | - | 8 |
| StrSheet_EquipmentSetData | 338 | 338 | - | - | - | - | - | - | 0 |
| StrSheet_Event | 252 | 252 | - | - | - | - | - | - | 0 |
| StrSheet_EventDialog | 185 | 185 | - | - | - | - | - | - | 0 |
| StrSheet_EventMatching | 72 | 72 | - | - | - | - | - | - | 0 |
| StrSheet_EventSystem | 14 | 14 | - | - | - | - | - | - | 0 |
| StrSheet_Field | 226 | 226 | - | - | - | - | - | - | 1 |
| StrSheet_FlagItem | 2 | 2 | - | - | - | - | - | - | 0 |
| StrSheet_FloatingCastle | 74 | 74 | - | - | - | - | - | - | 0 |
| StrSheet_GameStat | 5 | 5 | - | - | - | - | - | - | 1 |
| StrSheet_GmEvent | 49 | 49 | - | - | - | - | - | - | 0 |
| StrSheet_Guild | 179 | 179 | - | - | - | - | - | - | 1 |
| StrSheet_GuildCoOpDungeonEventPreset | 2 | 2 | - | - | - | - | - | - | 0 |
| StrSheet_GuildCoOpDungeonInfo | 2 | 2 | - | - | - | - | - | - | 3 |
| StrSheet_GuildCoOpDungeonStatPreset | 6 | 6 | - | - | - | - | - | - | 0 |
| StrSheet_GuildCoOpWindow | 6 | 6 | - | - | - | - | - | - | 1 |
| StrSheet_GuildCompetition | 81 | 81 | - | - | - | - | - | - | 0 |
| StrSheet_GuildMail | 3 | 3 | - | - | - | - | - | - | 0 |
| StrSheet_GuildQuest | 37 | 37 | - | - | - | - | - | - | 0 |
| StrSheet_HelpData | 101 | 101 | - | - | - | - | - | - | 0 |
| StrSheet_HeroSkill | 466 | 466 | - | - | - | - | - | - | 0 |
| StrSheet_HeroSkin | 69 | 69 | - | - | - | - | - | - | 4 |
| StrSheet_HuntingZoneEvent | 36 | 36 | - | - | - | - | - | - | 0 |
| StrSheet_HuntingZoneEventType | 12 | 12 | - | - | - | - | - | - | 1 |
| StrSheet_InGameStore | 6 | 6 | - | - | - | - | - | - | 1 |
| StrSheet_InputRestriction | 35 | 35 | - | - | - | - | - | - | 0 |
| StrSheet_InviteFriend | 57 | 57 | - | - | - | - | - | - | 0 |
| StrSheet_Item | 124096 | 124096 | - | - | - | - | - | - | 0 |
| StrSheet_KeyGuide | 28 | 28 | - | - | - | - | - | - | 0 |
| StrSheet_Leaderboards | 60 | 60 | - | - | - | - | - | - | 0 |
| StrSheet_LoadingImage | 193 | 193 | - | - | - | - | - | - | 0 |
| StrSheet_LordAchievement | 12 | 12 | - | - | - | - | - | - | 0 |
| StrSheet_Masstige | 35 | 35 | - | - | - | - | - | - | 1 |
| StrSheet_MiniGame | 107 | 107 | - | - | - | - | - | - | 0 |
| StrSheet_MonsterBehavior | 6398 | 6398 | - | - | - | - | - | - | 5 |
| StrSheet_Months | 13 | 13 | - | - | - | - | - | - | 0 |
| StrSheet_NPCGuild | 24 | 24 | - | - | - | - | - | - | 0 |
| StrSheet_NPCGuildGroup | 17 | 17 | - | - | - | - | - | - | 0 |
| StrSheet_NocTan | 15 | 15 | - | - | - | - | - | - | 0 |
| StrSheet_NotifyMessage | 29 | 29 | - | - | - | - | - | - | 0 |
| StrSheet_Npc | 2680 | 2680 | - | - | - | - | - | - | 0 |
| StrSheet_NpcArena | 72 | 72 | - | - | - | - | - | - | 0 |
| StrSheet_NpcLoc | 4049 | 4049 | - | - | - | - | - | - | 0 |
| StrSheet_NpcLocManual | 91 | 91 | - | - | - | - | - | - | 0 |
| StrSheet_Option | 157 | 157 | - | - | - | - | - | - | 1 |
| StrSheet_Parcel | 73 | 73 | - | - | - | - | - | - | 0 |
| StrSheet_Party | 8 | 8 | - | - | - | - | - | - | 1 |
| StrSheet_PassiveMainString | 19 | 19 | - | - | - | - | - | - | 0 |
| StrSheet_PassiveStatsDefine | 124 | 124 | - | - | - | - | - | - | 0 |
| StrSheet_Passivity | 24662 | 24662 | - | - | - | - | - | - | 0 |
| StrSheet_Petition | 84 | 84 | - | - | - | - | - | - | 0 |
| StrSheet_PetitionTitle | 7 | 7 | - | - | - | - | - | - | 1 |
| StrSheet_Politics | 75 | 75 | - | - | - | - | - | - | 0 |
| StrSheet_PremiumCompose | 809 | 809 | - | - | - | - | - | - | 0 |
| StrSheet_Quest | 24960 | 24960 | - | - | - | - | - | - | 0 |
| StrSheet_ReferAFriend | 13 | 13 | - | - | - | - | - | - | 0 |
| StrSheet_Region | 2444 | 2444 | - | - | - | - | - | - | 0 |
| StrSheet_ReplayMovie | 246 | 246 | - | - | - | - | - | - | 0 |
| StrSheet_Report | 11 | 11 | - | - | - | - | - | - | 0 |
| StrSheet_Reputation | 28 | 28 | - | - | - | - | - | - | 0 |
| StrSheet_ReturnUserGuide | 101 | 101 | - | - | - | - | - | - | 0 |
| StrSheet_RewardMessage | 14 | 14 | - | - | - | - | - | - | 0 |
| StrSheet_Rune | 28 | 28 | - | - | - | - | - | - | 0 |
| StrSheet_ScenarioDungeon | 15 | 15 | - | - | - | - | - | - | 0 |
| StrSheet_Seren | 87 | 87 | - | - | - | - | - | - | 0 |
| StrSheet_Servant | 234 | 234 | - | - | - | - | - | - | 0 |
| StrSheet_ServantAdventure | 23 | 23 | - | - | - | - | - | - | 1 |
| StrSheet_ServantAdventureField | 16 | 16 | - | - | - | - | - | - | 0 |
| StrSheet_ServantSkill | 225 | 225 | - | - | - | - | - | - | 0 |
| StrSheet_SkillPolishingEffect | 2479 | 2479 | - | - | - | - | - | - | 7 |
| StrSheet_SkillWindowPopUp | 3 | 3 | - | - | - | - | - | - | 1 |
| StrSheet_SlashCommand | 87 | 87 | - | - | - | - | - | - | 2 |
| StrSheet_SmartQuery | 32 | 32 | - | - | - | - | - | - | 0 |
| StrSheet_Social | 172 | 172 | - | - | - | - | - | - | 0 |
| StrSheet_Species | 12 | 12 | - | - | - | - | - | - | 0 |
| StrSheet_StackAttendanceEvent | 18 | 18 | - | - | - | - | - | - | 0 |
| StrSheet_StyleShop | 11 | 11 | - | - | - | - | - | - | 0 |
| StrSheet_Support | 11 | 11 | - | - | - | - | - | - | 0 |
| StrSheet_SystemMessage | 4410 | 4410 | - | - | - | - | - | - | 8 |
| StrSheet_TBACommon | 102 | 102 | - | - | - | - | - | - | 1 |
| StrSheet_Teleport | 258 | 258 | - | - | - | - | - | - | 0 |
| StrSheet_TerritoryLoc | 463 | 463 | - | - | - | - | - | - | 0 |
| StrSheet_TradeBrokerCategory | 87 | 87 | - | - | - | - | - | - | 0 |
| StrSheet_TrialAccount | 22 | 22 | - | - | - | - | - | - | 0 |
| StrSheet_Tutorial | 683 | 683 | - | - | - | - | - | - | 0 |
| StrSheet_UI | 6284 | 6284 | - | - | - | - | - | - | 0 |
| StrSheet_UnidentifiedItem | 27 | 27 | - | - | - | - | - | - | 0 |
| StrSheet_UserSkill | 6973 | 6973 | - | - | - | - | - | - | 0 |
| StrSheet_VIPBenefit | 20 | 20 | - | - | - | - | - | - | 0 |
| StrSheet_VIPMail | 7 | 7 | - | - | - | - | - | - | 0 |
| StrSheet_VIPStoreAvatar | 21 | 21 | - | - | - | - | - | - | 0 |
| StrSheet_VehicleSkill | 152 | 152 | - | - | - | - | - | - | 0 |
| StrSheet_WorkObject | 356 | 356 | - | - | - | - | - | - | 0 |
| StrSheet_WorkObjectLoc | 115 | 115 | - | - | - | - | - | - | 0 |
| StrSheet_ZoneName | 302 | 302 | - | - | - | - | - | - | 0 |
| Strsheet_ServantAdventureCompensation | 120 | 120 | - | - | - | - | - | - | 1 |
| StyleCostumeData | 430 | 430 | - | - | - | - | - | - | 3 |
| StyleEffectItemData | 841 | 841 | - | - | - | - | - | - | 2 |
| StyleFootPrintFxData | 795 | 795 | - | - | - | - | - | - | 14 |
| StyleShopItemList | 1249 | 1249 | - | - | - | - | - | - | 0 |
| StyleShopMotionList | 15 | 15 | - | - | - | - | - | - | 2 |
| StyleShopSetting | 11 | 11 | - | - | - | - | - | - | 4 |
| StyleShopSound | 4 | 4 | - | - | - | - | - | - | 1 |
| SuperArmorEffect | 61 | 61 | - | - | - | - | - | - | 14 |
| Support | 6 | 6 | - | - | - | - | - | - | 2 |
| SwimmingTerritory | 92 | 92 | - | - | - | - | - | - | 0 |
| Synthesizers | 62 | 62 | - | - | - | - | - | - | 0 |
| SystemMessageKeywordStyle | 10 | 10 | - | - | - | - | - | - | 2 |
| SystemMessageStyle | 89 | 89 | - | - | - | - | - | - | 5 |
| SystemOption | 130 | 130 | - | - | - | - | - | - | 7 |
| TBAChatClientConfigData | 48 | 48 | - | - | - | - | - | - | 20 |
| TBAPadButtonMap | 55 | 55 | - | - | - | - | - | - | 9 |
| TBARankConfigData | 2 | 2 | - | - | - | - | - | - | 1 |
| TBARankData | 11 | 11 | - | - | - | - | - | - | 3 |
| TBASelectModeListData | 3 | 3 | - | - | - | - | - | - | 3 |
| TaskDef | 463 | 463 | - | - | - | - | - | - | 9 |
| TeleportData | 2137 | 2137 | - | - | - | - | - | - | 0 |
| TeleportTerritory | 3 | 3 | - | - | - | - | - | - | 1 |
| TerritoryData | 491652 | 491652 | - | - | - | - | - | - | 9 |
| TextureCacheList | 1 | 1 | - | - | - | - | - | - | 0 |
| TexturedFonts | 481 | 481 | - | - | - | - | - | - | 10 |
| TokenExchangeSystem | 1 | 1 | - | - | - | - | - | - | 0 |
| TooltipColorList | 10 | 10 | - | - | - | - | - | - | 0 |
| TooltipFormat | 171 | 171 | - | - | - | - | - | - | 175 |
| Tooltipstyle | 50 | 50 | - | - | - | - | - | - | 2 |
| TradeBrokerCategory | 104 | 104 | - | - | - | - | - | - | 1 |
| TradeBrokerSetting | 14 | 14 | - | - | - | - | - | - | 1 |
| TrialAccount | 17 | 17 | - | - | - | - | - | - | 7 |
| TutorialData | 532 | 532 | - | - | - | - | - | - | 16 |
| UIDefaultData | 14 | 14 | - | - | - | - | - | - | 2 |
| UIKeyString | 72 | 72 | - | - | - | - | - | - | 0 |
| UISoundEffectData | 387 | 387 | - | - | - | - | - | - | 1 |
| UIState | 113 | 113 | - | - | - | - | - | - | 8 |
| UITextureSizeTable | 23602 | 23602 | - | - | - | - | - | - | 1 |
| UnarmedWeaponOffsetCustomizeList | 351 | 351 | - | - | - | - | - | - | 10 |
| UnidentifiedItemData | 6 | 6 | - | - | - | - | - | - | 0 |
| UnifyShapeData | 41 | 41 | - | - | - | - | - | - | 11 |
| UserAttachEffectData | 1997 | 1997 | - | - | - | - | - | - | 18 |
| UserData | 1402 | 1402 | - | - | - | - | - | - | 8 |
| UserIKControl | 983 | 983 | - | - | - | - | - | - | 35 |
| UserInUse | 90 | 90 | - | - | - | - | - | - | 1 |
| UserShaderData | 99 | 99 | - | - | - | - | - | - | 15 |
| UserShape | 100 | 100 | - | - | - | - | - | - | 10 |
| UserToolData | 37 | 37 | - | - | - | - | - | - | 6 |
| VIPBenefit | 71 | 71 | - | - | - | - | - | - | 4 |
| VIPShop | 1116 | 1116 | - | - | - | - | - | - | 2 |
| VIPStoreAvatar | 46 | 46 | - | - | - | - | - | - | 5 |
| VIPSystem | 13 | 13 | - | - | - | - | - | - | 7 |
| VehicleData | 5969 | 5969 | - | - | - | - | - | - | 34 |
| VehicleExSoundData | 2 | 2 | - | - | - | - | - | - | 2 |
| VehicleSkillIconData | 126 | 126 | - | - | - | - | - | - | 1 |
| VideoOption | 92 | 92 | - | - | - | - | - | - | 43 |
| VillagerDialog | 31550 | 31550 | - | - | - | - | - | - | 2 |
| VillagerMenu | 2626 | 2626 | - | - | - | - | - | - | 1 |
| VoiceCustomize | 12 | 12 | - | - | - | - | - | - | 3 |
| VoiceIconData | 4 | 4 | - | - | - | - | - | - | 0 |
| VoiceScriptTypes | 3 | 3 | - | - | - | - | - | - | 1 |
| WarMusicData | 9 | 9 | - | - | - | - | - | - | 4 |
| WeakPointEffectAttachBoneList | 28 | 28 | - | - | - | - | - | - | 1 |
| WeakPointEffectData | 147 | 147 | - | - | - | - | - | - | 28 |
| WeaponData | 24132 | 24132 | - | - | - | - | - | - | 22 |
| WeaponFx | 3359 | 3359 | - | - | - | - | - | - | 13 |
| WeaponMaterialParam | 66 | 66 | - | - | - | - | - | - | 7 |
| WeaponSoundData | 24037 | 24037 | - | - | - | - | - | - | 4 |
| WeaponStatusConfig | 9 | 9 | - | - | - | - | - | - | 4 |
| WorkObjectData | 712 | 712 | 327 WorkObject | 111 | 111 | Interactions | 1 e.g. player_counts_gauges_conversations_work_objects_and_wipes_start_groups | 0/6962 | 5 |
| WorkObjectShape | 577 | 577 | - | - | - | - | - | - | 7 |
| WorldData | 437 | 437 | - | - | - | - | - | - | 100 |
| WorldFestival | 133 | 133 | - | - | - | - | - | - | 0 |
| WorldMapMarkerStyle | 226 | 226 | - | - | - | - | - | - | 8 |
| WorldProfile | 4 | 4 | - | - | - | - | - | - | 1 |

## Field candidates by sheet

- AIData - avoidSkillId, cooltime, enable, hpResetWhenCombatEnd, moveInTerritory, msgImmediately, noMove, recentPcBehiviorTime, targetDistance, timeout
- Abnormality - ShaderOnAlly, ShaderOnMy, ShaderOnOther, alwaysVisibleEffect, appearEffectId, appearShader, arcaneFxId, attackEffectId, damageEffectId, disappearEffectId, disappearShader, effectId, effectPart, effectTime, group, isBlockOtherSpecialShader, isEnemyCheck, isHideOnRaid, isHideOnRefresh, isShow, isStartPostProcessEffect, linkEffectDuration, linkEffectResource, overlayEffectId, overrideShaderCondition, postProcessAppearTime, postProcessDisappearTime, postProcessEffectDelayTime, postProcessEffectIds, postProcessId, stopByRelax, useDamageFont
- AbnormalityIconData - iconName
- AccCustomizeData - useCustomize
- Accessory - attachBone, desc, doNotValidateForPremiumHair, emitter, exclusiveSlot, includeAnimationParts, inheritParentSRT, mesh, partsId, physicsAsset, slot
- AccessoryColorVariation - colorVar
- AccessoryNameplateHeight - nameplateHeight
- AccessoryTransformSettingList - delta, maxtext, mintext
- AccessoryUpHairData - bForcedUseUpdoHair, bUseUpdoHair
- AccountBenefit - awesomiumRewardButtonText, clickable, customLobbyString, displayPosition, iconName, normalRewardButtonText
- AccountData - arbiter, character, ip, port
- AccountTrait - enable, order
- AchievementGradeInfo - desc, needRate, startDate
- AchievementList - absolutelyHidden, compare, compareId, desc, detail, excludeAlmost, hidden, iconName, isCompensation, isGrade, isSummary, isSummaryCounting, normalImage, overImage, pressImage, referStr, referType, sortGroup, str1, str2, str3, summaryId, tbaOnly
- ActPoint - pointRecoveryRateForAccountTrait
- ActionCameraData - dependsOnPlayerDir, desc, endAngle, endDistance, on, shakePower, shakeSpeed, startAngle, startDistance, startPitch
- ActionVolumeState - vehicleunmount
- AddtionalUIPosSetting - state, x, y
- AeroSet - aeroSet, defaultAeroSet
- AfterImageData - blendOutTime, despawnDelayTime, frameDelay, overlayFx, posX, posY, posZ, rotX, rotY, rotZ, shaderStrength, updatePeriod
- AgitData - baseSellPrice, codeName, continent, mapGuardId, mapSectionId, mapWorldId, rent
- AgitVillagerData - buysell, enter
- AiTemplate - alertAngle, alertRadius, angerBehaviorId, angerBehaviorType, attackId, attackProb, attackTension, avoidProb, avoidSkill, avoidSkillId, checkInterval, concurrentAttackDuration, cooltime, cooperationProb, cooperationTension, distanceRate, distanceType, escapeDuration, formationAttackId, formationAttackProb, formationCheckTime, formationId, immediateAttackId, isDirectionRevision, maxHpRatio, maxLeaderDistance, minHpRatio, minLeaderDistance, motionId, moveMaxDistance, moveMinDistance, moveProb, moveRadius, nextAttackId, nextAttackProb, normalBehaviorId, normalBehaviorType, offFlockOnAngerMode, offFlockOnNormalMode, orderId, orderType, playSocialWhenFirstAggro, preProcess, probActiveMove, probAvoid, probMove, probSocial, rotateTime, sendOrderId, sendOrderMaxCount, sendOrderRange, sendOrderRefTarget, sequentialAttackDelay, shorttermTargetProb, shorttermTargetTension, socialProb, stWorkId, targetDistance, timeout, watchRotateAngle, watchRotateTime, workId
- AirReactionData - collisionHeightIncrease, shakeDegree
- AnimEffectData - absoluteOffsetLoc, bGround, boneName, detach, playRate, posX, posY, posZ, removeDupEffect, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ
- AnimSoundData - fadeOutTime, soundcue, soundcueother, volume
- AnimationData - moveDistance1, moveDistance2, moveDistance3, moveDistance4, moveDistance5, moveDistance6, moveDistance7, rootRotate, rotateYaw
- AoiStackInfo - defaultLayer
- ArcaneFx - attachBoneOrSocketName, resource, rotate, weaponStatus
- Area - areaName, campId, desTex, disableItemId, floor, flyHeightLimit, flyType, ignoreObstacleShortTel, licenseAbnormality, licenseAbnormalityOperator, licenseAchievement, licenseHeightLimit, licenseLevel, licensePriority, licenseQuest, maze, optimizeOption, pcMoveCylinder, pk, protect, recallReviveContinentIdB, recallReviveContinentIdC, restBonus, ride, vender, worldMapGuardId, worldMapSectionId, worldMapWorldId
- AreaList - desc, originZoneX, originZoneY, superlow, x, y
- ArtConfig - a, b, barrierDestroyTime, barrierHitTime, barrierOffTime, barrierOnTime, blend, blendTime, downTime, endRes, enterEffectId, fail, g, markerHeight, markerWidth, mesh, minimumInterval, moveSpeedFactor, npcShapeId, position, power, progressRes, r, repeatProgressRes, repeatStartRes, rotationX, scaleFactor, shaders, startRes, subTitleColor, subTitleSize, success, summonEffectId, sunDist, target, taskColor, taskSize, titleColor, titleSize, upTime, zeroTime
- ArtisanConfig - iconPackageName, masterIcon, nameStrColor, produceSkillId, successDelayTime, successSoundId, titleId
- AttachEffectCondition - overlap
- AttachMeshData - attachBoneName, despawnEffectId, location, rotation, shape, spawnEffectId
- AttachObjectData - attachBone, attachShapeId, despawnTime, location, rotation, spawnAnim, spawnTime, waitAnim
- AutoWorldProfile - continent
- AutoWorldProfileResult - continent, totalStaticTextureSize
- BFHelpData - backgroundImage, imagePath, imageStringId, mapPos, showInfoString, titleStringId
- BGMList - fadeTime, music
- BalloonGuide - by, dialogList, dialogSide, enableList, guideId, isScriptEditable, isShowOverlayOnly, isShowScriptOnly, mapId, posX, posY, rectEnd, rectStart, scriptId, specialbutton, subValue, tab, uiName
- BannerSetting - backgroundImage, classStringId, descStringId, imagePath, readableId, titleStringId
- BannerStyle - changedLowTextId, dateTextId, lowTextId, middleTextId, readableId, titleTextId
- BasicActionData - anim, applyMoveInvincibleWhenCannotPassThrough, blockMove, blockRotate, cameraHeightExp, cameraHeightRate, cameraHeightRateNear, cameraHeightTransitionDist, cameraOffsetExp, cameraOffsetInwardSpeed, cameraOffsetLeftSide, cameraOffsetMaxMinSpeed, cameraOffsetMaxOffset, cameraOffsetMaxSpeed, cameraOffsetMinMaxSpeed, cameraOffsetMinOffset, cameraOffsetMinSpeed, cameraOffsetOutwardSpeed, cameraPitchMax, cameraPitchMin, cameraZoomMax, cameraZoomMin, cameraZoomSpeed, crosshair, crosshairXPos, crosshairXPosOnHorse, crosshairYPos, crosshairYPosOnHorse, decalDirection, decalDistance, decalEffect, desc, heightRatio, isLooping, modeInAnim, modeInEffect, modeLoopEffect, modeOutAnim, modeOutEffect, modeRunAnim, modeWaitAnim, modeWalkAnim, socialMotionIdWhenAngerEnd
- BattleFieldData - BuyMenuId, abnormalId, aero, alarmCoolTime, alarmWhenHpBelow, allServerName, assistMagneticEffectId, attackGuideImage, attackGuideString, autoReviveSec, baseAttackShowInterval, baseAttackShowSec, basicGradePoint, battleFieldId, bfTeamNamePlateColorId, bigObjectNpcId, blendTime, blue, blueOccupation, blueTeamFixEffectId, blueTeamName, blueTeamStartScore, blueToRed, checkBoxType, classCompetition, closeHour, competitionPointReward, day, dealPoint, defenceGuideImage, defenceGuideString, desc, desertionAbnormalityId, drawMessage, enter, fadeTime, feverGaugePosX, feverGaugePosY, feverTime, finalBlowHelperWP, finalBlowWP, finish, guideEffectId, guideText, healPoint, helpDataId, imgPath, isLevelRevision, killMagneticEffectId, killPoint, loseMessage, mapImgName, matchingInSameWorldServer, maxRevisionLevel, maxRound, maxTeamMember, minChatbanEnableMemberCount, minTeamMember, minWarPointForRank, minWarPointForReward, minuteLeft, myServerName, nStrongholdPackageName, neutToBlue, neutToRed, objectNpcId, observerKey, observerViewDistance, occupiedGauge, on, openHour, posDir, preCombatSec, reason, red, redOccupation, redTeamFixEffectId, redTeamName, redTeamStartScore, redToBlue, refreshTime, resourceSize, resourceType, revisionLevel, reviveSelectable, rewardAmount, rewardId, roundMinCountDown, roundTime, roundTimeSec, ruleId, scoreDifferenceMax, scoreDifferenceMin, shareAlarmSec, skillSetId, smallObjectNpcId, spawnPos, stackCount, targetType, team, teamColorSet, teamMarkerImagePath, techPoint, tensionScore, toAttackSec, tombDir, tombPackageName, tombPos, typeName, useGuideImage, useObserverMode, usePlayPoint, victoryRound, victoryScore, whichSide, winMessage, winReward
- BattleInfoData - color, easeInOut, endDistance, endWeight, fixedFontZOffset, followOffset, followPlayer, font, isAttacker, maxFontSize, minFontSize, nocTanGrade, performer, postfix, power, prefix, ratio, startDistance, startWeight
- BattleMusicData - fadeTime, finishQue, minPlayTime, soundQue
- BattlePassExp - expNeeded
- BattlePassMission - iconResourcePath, kindStrId
- BeamEffectData - attachTerm, attachTime, boneName, defaultBoneList, defaultBoneName, detachTerm, fixEndpointTime, from, holdTime, offsetHeight, offsetJitter, resource, to
- BehaviorRecorder - Value, effect, exclusiveId, next, slot, strValue, target, timeLimit
- BettingData - inputEnable, maxValue, minValue, subText, titleText, unitValue, voteEnable
- BoardData - defaultText, inputable, listMaxCount, noticeText, width
- BookmarkData - desc
- BossGage - canDouble, eraseWhenDead, hideHPBar, layer, shakingCondition, showCondition
- BuffSkillList - pcLevelOver, pcLevelUnder
- BuildObjectData - fontColor, fontSize, maxMsg, nameplateHeight
- BuildObjectShape - animTree, mesh, resourceSize, resourceType
- BuildVersion - version
- BulletData - mesh, startBone
- BuyMenuData - resetTime, resetType
- CacheAnimSoundData - resource
- CacheEffectData - resource
- CacheNpcShapeData - animTree, mesh
- CameraData - absoluteRotation, attachDist, attachPitch, attachYaw, extraHeight, extraOffset, fov, innerRadius, location, maxPitch, maxZoom, minPitch, minZoom, moveSpeed, outerRadius, power, repositionExp, rotateExp, rotateSpeed, rotation, timeScale, warmingUpExp, warmingUpTime, zoomExp, zoomSpeed
- CardCollectionBookFilterData - labelStringId, mainTab, readableId, refId, refIdRange, statRefId, subTab, typeId
- CardCombineList - allCardMinLevel, cardCategory
- CardCompose - cardKindAmount, eachCardAmount, failMileagePerCard, featuredProductNotification, itemTableId, jackpotAmount, labelStringId, orderId, refId, requiredCardLevel, rewardItemId, rewardMileage, seasonCardItemId, seasonGroupListId, seasonTitle, text, tooltipText
- CardTemplateData - collectionBookPoint, effect, image, needAmountForActivation, superiorCardItemId
- ChainData - boneName, chainCount, defaultDamping, gravity, kDampingBend, kDampingShear, kDampingStruct, kSpringBend, kSpringShear, kSpringStruct, length, springLengthRate, springMass, tickness
- ChangeColorData - brightnessFactor, colorVar, maxBrightnessFactor
- ChangeColorListData - colorId, lifeItem, randomMinValue, selectOption
- ChangeEnchantFx - changeFxId, changedEnchantStep, originEnchantStep
- ChangeLookData - optionalHairToneId, resultCancel, selectCount
- ChangeShortCutIcon - skillIdFrom, skillIdTo
- ChangeableLevel - defaultGroupId, revertGroupId, taskId
- CharmIconData - charmId, iconName
- ChatClientConfigData - autoInputChange, color, defaultInputChannel, fontSize, high, includeChannels, includeGroups, low, makeNameLink, maxExposeSec, maxLength, minExposeSec, msgColor, opacity, partyAutoInputChange, showChannelName, static, useHtml, userColor, width
- CheckPackageSizeData_Deployed - fileName, fileSize
- CityWarList - toolTipId, useWeaponOutMotion
- ClassEnhanceEffectList - changeSkillIconFrom, changeSkillIconTo, changeSkillIdFrom, changeSkillIdTo, showChangeIconUI
- ClassEnhanceList - passiveId, sortIdx
- ClassExceptionData - from, materialName, param, postprocessId, to
- ClassInfo - className, gaugeInfo, gaugeMax, infoId, infoName, maxGauge, minGauge, restrictedString
- ClimbingTerritory - areaName, endPos, finalPos, showGuideEffect, startPos
- CoherentGTWeb - imageHeight, imageWidth, localization, useSession, webUrl
- CollectionBook - combineListSelectAmount, duplicateEquipableCardPropertyAmount, equipableCardAmount, maxCost, needPoint, rewardItemId, subTabStrId, typeStrId
- CollectionCommonData - distance, easyProbOver, easyProbUnder, extractorDistance, hardProbOver, hardProbUnder, normalProbOver, normalProbUnder, path, typeName
- CollectionSkill - correctionValue, gradeProficiencyLimit, maxProficiencyLimit, pickSkillType, profCorrectionDivier, skillGrade
- Collections - collectingSound, despawnDuration, despawnEffectId, despawnStartTime, effect, guideEffectId, neededProficiency, pickSkillType, questCollection, silhouette, typeName
- CombatDesign - DurationMax, DurationMin, HpRatio, HpRatioDeltaMax, InvokeHpDelta, Strength, StrengthMax, StrengthMin
- CompetitionDungeon - classCompetition
- ContinentData - channelMax, disableChannelListBtn, isSpecificSpace
- CreateCharData - conditionLevel, continent, dist, movieId, preConditionLevel
- CreditsData - param1, param2
- CrestCostData - detachMoney
- CrestData - recommendationMargin, recommendationPriority, showCrestRemainedInfoIfGreaterThan
- CrestIconData - crestId, iconName
- CustomExItem - color, customizingName, enableItemList, fontSize, maxLen, param, partId
- CustomizeIconData - iconName
- CustomizeKeyData - command, keymapName, uiName
- CustomizePadButtonData - command, keymapName, uiName
- CustomizingItems - takeSlot
- DailyPlayGuideQuest - autoStartType, failOnUserDead, groupName, itemIconId, itemName, journal, monsterHuntingZoneId, monsterTemplateId, overLevel, partyConstraint, probability, realHuntingZoneId, returnTaskId, seqDistribution, suitableLevel, suitableMemberCount, targetHuntingZoneId, targetNpcTemplateId, taskId, unitedParty
- DailyQuest - limitAccomplishCount
- DarkRiftData - availableMinLevel, guardId, questUserCount, sectionId, worldId
- DarkRiftDisplayConfig - aeroBlendingRadiusFactor, aeroCylinderHeight, aeroLengthOfVolume, aeroRadiusMultiplier, animSetName, animTreeName, areaSpreadSpeed, asyncLoadDistance, centerDecalEffectId, centerDecalEffectRadius, centerDecalWallEffectId, color, curtainSliceCount, curtainSliceLength, curtainStaticMeshName, deathScriptId, displayRange, effectIdList, initialSpawnScriptId, mapMarkerCongestedRange, mapMarkerFullyCongestedRange, mapMarkerMildlyCongestedRange, originZOffset, partyMatchingPopupSec, primaryAeroWeight, scriptId, secondaryAeroWeight, skelName, spawnHeight, waitScriptId, withdrawalScriptId
- DarkRiftNpcData - bonusReputationRatio, maxUserCount, minUserCount, pushCount
- DarkRiftReward - itemCount, reputationId
- Data - continent, initWear, startContinentId
- DecoUI - imagePath, viewId, width, x, y
- DecompositionData - onlyBoundedPc
- DefaultShortcutData - column, line, tutorial
- DefaultSkillSet - activeSkillIdList
- DeliveryMenuList - price
- DesignConfig - dungeonRankDialogColor, dungeonRankDialogSize, questDialogColor, questDialogSize, targetUpdateTime, villagerDialogColor, villagerDialogSize
- DirectionalWeakPointEffectData - effectId
- DropItemMesh - boneName, effectId, explodeZExp, fallZExp, maxDuration, maxPeakZRatio, minDuration, minPeakZRatio, offSetZ, xyExp
- DualOptionData - changeProgressTime, openLimitEnchantCount, openProgressTime
- Dungeon - cutDigits, defaultGroupId, digitStringId, enterLimitCount, exitDir, forceRestore, npcHp, retryId, scenarioQuestId, scenarioUIOn, targetNpc, timeValue, updateFrequency, vlaue
- DungeonConstraint - enterLimitCountPerWeek
- DungeonMatching - addItemAmount, addItemTemplateId, dungeonLevel, killCount, refreshTime, withdrawalAbnormalitySec
- DungeonRank - minPoint
- DungeonRecommend - itemIdList, tooltipStrId
- DungeonResonance - DifficultyType, VariantId, aeroSet, aeroSetEndBlendTime, aeroSetEndDelayTime, aeroSetStartBlendTime, aeroSetStartDelayTime, needEntranceItemCount, variantId
- DungeonResonanceBonusCompensationList - bagName
- DungeonResonanceEventPreset - specializedContinentId
- DungeonResonanceImprintInfo - addResonancePassiveId, resonanceReinforceLevel
- DungeonRetry - clearCount, reviveLimit
- DungeonSoundData - fadeTime, resource
- DungeonWorkData - confirmBtnTooltip, dungeonId, dungeonIds, dungeonLevel, innerText, isDummy, maxWorkCount, medal, minWorkCount, numOfGrade, randomBonusRate, tooltipText, useRankId, workTooltip
- DynamicGeoData - animTree, mesh, phat, sound
- EffectData - allowDelayTime, bForceVisibleEffect, bGround, bHideWithSkeleton, bNamePlateBased, bNotAllowedOverlapped, bOnlyShowPlayer, boneName, depth, detach, fixRotation, offsetLocMethod, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, subBoneName, subBoneName2, worldSpawn
- EffectOptimizeData - clientLOD, finalIndexList, indexList
- EffectSoundData - cue, cueOther, des, 분류
- EmitterSound - cue, particle, volume
- EmoticonData - offsetX, offsetY, resourceName
- EnchantData - awakenMaxCount, baseCost, enchantProb, good, masterpieceMaxCount, materialCount, normalMaxCount, resultItemAmount, scrollCount, scrollId
- EnchantEquipmentBalance - partsList, rankList
- EnchantFx - deco1, deco2, flame, fxBoneName, fxOffset, fxPlayRate, fxResource, fxRotate, fxScale, glow, spark, weaponPosition, weaponStatus
- EnchantPopup - footerStringId, headerStringId, key, leftStringId, recommendStringId, rightStringId, titleStringId
- EnchantRecommendation - enchantCountMax, enchantCountMin, materialRareGradeSeq, rankMax, rankMin, scrollItemSet, scrollSeq, storeName
- EnchantRenewal - link
- EnvCaseData - blessed, carpet, cursed, dirt, grass, grass_yellow, gravel, inWater, inWater_height, metal, onWater, reed, rock, sand, snow, swamp, swimming, wood
- EnvCaseEffectData - boneName, detach, playRate, posX, posY, posZ, rescaleMethod, rotX, rotY, rotZ, scaleX, scaleY, scaleZ
- EpData - delay, effectId, epGrade, from, iconAttrList, iconName, isSystemOn, minEpLevel, parameter, titleText, to
- EpIconData - iconAttr, iconName, iconSpecial
- EpPerk - sortNum, spentEp, value2, value3, value4
- EquipmentData - atkRate, balanceRate, defRate, impactRate, lock, magicalAttackMin, physicalAttackMin
- EquipmentEnchantSubItem - avoidDamagedAmount
- EquipmentEvolutionData - awaken, masterpiece, resultEnchantStep, resultTemplateId, targetEnchantStep, useSimplePopupMessage
- EquipmentExpData - maxExp, supExp
- EquipmentInheritanceData - artifact, awaken, enchant, masterpiece, resultTemplateId, scroll
- EquipmentLookInfoData - amanFemalePartid, amanMalePartid, assassin_poporiFemalePartid, barakaMalePartid, castanicFemalePartid, castanicMalePartid, engineer_castanicFemalePartid, engineer_highelfFemalePartid, engineer_poporiFemalePartid, fighter_humanFemalePartid, fighter_humanMalePartid, fighter_poporiFemalePartid, fighter_poporiMalePartid, glaiver_castanicFemalePartid, glaiver_poporiFemalePartid, highelfFemalePartid, highelfMalePartid, humanFemalePartid, humanMalePartid, poporiFemalePartid, poporiMalePartid, soulless_poporiFemalePartid
- EquipmentSetData - equipPos, equipmentEffectSetId, itemDelegatorName
- EquipmentSetEffectData - attachBone, desc, emitter, playRate
- EventDialog - dialogStrId, imgPath, pingLoc, titleStrId
- EventMatching - additionalSortPriority, buttonString, cancelString, completeString, day, enable, fieldEvent, guildString, image, messageString, minimapTooltip, recommend, recommendMaxItemLevel, showHotkey, showReputationPointByLevel, subCopy, switchTime, tipString, tipStringBattleField, tipStringCommon, tipStringDungeon, tipStringField, totalCheckDay, tutorialId, typeString, uiCompleteString, uiName, uiProgressString, uiTitle, zoneNameId
- EventSystem - eventButtonTextId, eventTextId, eventTitleId
- FatigueConfig - maxProduceFatiguePoint
- FestivalSeason - areaName, newAreaName
- Field - aeroBlendingRadiusFactor, aeroCylinderHeight, aeroLoc, aeroName, areaSpreadSpeed, asyncLoadDistance, dividerPercent, effectIdList, eventSize, iconId, markerPos, markerScaleX, markerScaleY, markerType, primaryAeroWeight, reviveTownNameId, rustleSoundOff, secondaryAeroWeight, startPos, target, targetRadius, titleString
- FieldEvent - banGuideRemainTime, banTime, bottomUITitleStrId, channelFullGuidePopupTime, color, itemTemplateIdList, limitTimeSec, showMaxLevel, showMinLevel, sizeStrId
- FishingData - accelMoveSpeedPerSec, basicMoveSpeedPerSec, boxCrushTime, boxRecoveryTime, boxSpeedPerSec, effectId, fishForceCoolTime, fishForceDistance, fishForceDuration, fishWidth, fishingChargeLevel, fishingChargeTime, fishingSkillId, floatEffectId, flowDistancePerSec, gameLevel, helloSkillId, initFishPosition, limitTime, maxBoxPosition, maxBoxWidth, minBoxPosition, minBoxWidth, miniGameWholeLength, reelEffectId, reelHideTime, reelStartDistance, rodMeshName, tutorialScriptId
- FishingResourceData - animPlayRate, bodyAnimName, floatAnimSetName, floatBoneName, floatFlyingBoneName, floatMeshName, isLooping, reelAttachBone, rodAnimName, rodAttachBoneName, rodMeshName, rodReelAttachBoneName, sobAnimName
- FloatingCastle - baseLevelLoadedWeight, baseLevelVisibleWeight, cullDistanceWeight, groupName, levelName, maxDistanceWeight, partsChangeCoolTime, skyOffset, superLowLevelLoadedWeight, superLowLevelVisibleWeight, volumeLoadDistance
- FloatingCastlePartsItem - buyMax, equipSound, guildCoin, usedSound
- FloatingCastleSetEffectList - effectIdList, location, partsIdList, position, slot
- FloatingCastleSetParts - bodyPartsId, wallPartsIdList
- FloatingCastleShape - boneName, defaultBodyPartsId, defaultCastlePartsId, defaultDistance, defaultPartsId, defaultPitch, defaultWallPartsId, defaultYaw, defaultZ, location, maxDistance, maxZ, minDistance, minZ, moveRate, namePlateHeight, position, screenXmax, screenXmin, slot
- FluidInfluence - flowFrequency, flowNumRipples, flowSideMotionRadius, flowSpeed, flowStrength, flowWaveRadius, raindropAreaRadius, raindropFillEntireFluid, raindropRadius, raindropRate, raindropStrength, sphereInnerRadius, sphereOuterRadius, sphereStrength, waveFrequency, wavePhase, waveRadius, waveStrength
- FlyObjectData - accel, loop, moveInterval, speedLimit
- FlyingData - accel, backAdditionalCharacterPitch, backwardSpeed, basicCost, blurBlendTime, boostCameraRotateLimit, boostCost, boostSideMoveRate, descentCharacterMaxPitch, descentCharacterMinPitch, descentCost, descentMaxDegree, descentMaxSpeed, descentMinDegree, descentSpeed, fallingByLimitSpeed, fastFOV, fastSpeed, flightEnergyAlarmPercent, forwardSpeed, guideShowTime, idleAdditionalCharacterPitch, maxCameraPitch, maxCharacterRoll, maxFlightEnergy, minCameraPitch, moveAdditionalCharacterPitch, normalFOV, recoveryEnergy, rotateSpeed, upCost
- FontSwapList - bgScale, packageName
- FootStepSound - carpet, dirt, dirt_dark, grass, grass_yellow, gravel, inwater, metal, onwater, reed, rock, sand, snow, swamp, wood
- Friendship - conditionPoint, criteria, summonCoolAbnormality
- Gacha - featuredProductNotification, memo, notify
- GambeItemData - group
- GambleBoxData - animTree, effect, gambleBoxType, gambleItemType, mesh, sound
- GmEvent - adminNotRunningString, adminRunningString, afterStart, alimUISoundId, aliveUserString, alreadyClose, beforeStart, desc, minChannelId, normalRewardString, notRemain, notyetClose, onEnd, onExceed, onProgress, pointRewardString, quiz, remain, repeQuiz, teleportDataStringId
- GroundBoostData - accel, blurBlendTime, boostCameraRotateLimit, boostCost, boostEnergyAlarmPercent, boostFOV, boostSpeed, maxBoostEnergy, recoveryEnergy, rotateSpeed
- GuideEffect - bfCheckSide, cameraOriented, distFromObject, effectId, notCareOption, relatePos
- GuildCallData - bossRemovalPostProcessIds, img, itemDropEffect, needItemCount
- GuildCoOpDungeon - aeroSet, aeroSetEndBlendTime, aeroSetEndDelayTime, aeroSetStartBlendTime, aeroSetStartDelayTime, variantId
- GuildConfig - commission, coolTimeDay, guildSize, maxDeclareCount, maxRate, minRate, protectiMin, resetTime
- GuildEmblem - forever
- GuildQuest - desc, targetNameString, territoryId
- GuildQuestconfig - ascendingOrder, concurrent, guildSize, needBalderionCoin, resetHour, rewardStep
- GuildSearchData - guildStyleType, maxMember
- HardModeList - imgUrl, itemLevel, maxDifficulty
- HelpData - flash, image, movie, text
- HeroAttachEffectData - bAccessById, bGround, boneName, desc, detach, heroTemplateId, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, worldSpawn
- HeroBasicActionData - anim, blockMove, blockRotate, cameraHeightExp, cameraHeightRate, cameraHeightRateNear, cameraHeightTransitionDist, cameraOffsetExp, cameraOffsetInwardSpeed, cameraOffsetLeftSide, cameraOffsetMaxMinSpeed, cameraOffsetMaxOffset, cameraOffsetMaxSpeed, cameraOffsetMinMaxSpeed, cameraOffsetMinOffset, cameraOffsetMinSpeed, cameraOffsetOutwardSpeed, cameraPitchMax, cameraPitchMin, cameraZoomMax, cameraZoomMin, cameraZoomSpeed, crosshair, crosshairXPos, crosshairXPosOnHorse, crosshairYPos, crosshairYPosOnHorse, decalDirection, decalDistance, decalEffect, modeInAnim, modeInEffect, modeLoopEffect, modeOutAnim, modeOutEffect, modeRunAnim, modeWaitAnim, modeWalkAnim, socialMotionIdWhenAngerEnd
- HeroData - activeSkillIdList, attackSpeed, classType, column, crowdControl, deathEffectId, deathNameplateHeight, defaultSkinId, desc, heroSkinGroup, iconResource, inputString, line, lv, maxAdditionalGauge, maxStackPoint, minStackPointRequire, move, nameplateHeight, operationDifficulty, passiveSkillIdList, periodSecondBeforeBlink, promotionHero, recoveryStartTime, referenceClass, sequence, stackPointPeriod, staminaType, survival, thumbnailPath, useStack
- HeroIKControl - allowRotationX, allowRotationY, allowRotationZ, bendAxis, blendInTime, blendOutTime, boneName, boneNames, defineUpAxis, down, enableFootUpDir, enableLimit, forDamageMotionBounceOnly, invertBendAxis, invertLookAtAxis, invertUpAxis, limitBasedOnRefPose, limitHeight, lookAtAxis, maxAngle, maxAngleVariation, maxTargetRadius, minAngleVariation, minTargetRadius, pitchMax, pitchMin, pitchSpeed, targetLocationInterpSpeed, targetRangeAngle, upAxis, yawImpulse, yawMax, yawMin
- HeroIdleMotionData - inWeaponStart, isWeaponOut, motionName, outWeaponStart, weaponScale
- HeroShape - accPart1, accPart2, accPart4, animSetAttach, animSetFace, animSetHair, animSetTail, animSetWeapon, baseRunSpeed, baseWalkSpeed, bodyPart, branchStartBoneName, customFace, customHair, customHairTone, customMakeup, customPreset, customSkinTone, facePart, footPart, hairPart, handPart, heroTemplateId, hitEffectId, hitEffectId2, lowShapeId, mesh, shapeTemplate, weaponPart
- HeroSkillIconData - iconName
- HeroSkinData - classType, heroSkinStrSheetId, illustrationPath
- HeroWorldData - beforeEnterBattlefieldCountSecondTime, bulkOpenCount, classType, continent, desc, expNeeded, isTBAModeAvailable, openStoreInClient, postStringId, preStringId, selectHeroSecondTime, transparentShaderName
- HighwaySound - enter, leave, loop
- HitRangeAutoGrouping - groupingThreshold
- HitRangeDecalDefine - exceptionId, resourceName, useRadiateTimer
- HitSoundData - attacker, cue, target
- HpGaugeColorSetting - blue, green, red
- HuntingZoneAreaList - desc
- HuntingZoneRelationList - relatedHuntingZoneId
- IconList - adjustZ, animTree, mesh
- ImageSheet_Item - illustrationPath
- InGameStore - dispName, enable, filter, iconType, order, resource, sec, tag, tags
- InputRestrictionData - awareNarrowWord, client, exact, exclude, from, if, include, onFail, readableId, replace, server, table, target, to
- InventoryExpansionCost - representItemTemplateId
- InventoryFilter - desc, labelStringId, readableId, targetCombatItemSubTypeList
- InventoryInfo - defaultPocketNameId, isTeraShopOpen, nameChangeMoney, noneFilterNameId, pocketOpenAchievementId, separatorFilterNameId, totalFilterNameId
- InviteFriend - codeUseCountMax, functionState, hostUserMinLevel, newUserLevel, newUserMaxLevel
- ItemConversion - animTree, failEffectId, mesh, successEffectId, waitEffectId
- ItemData - accessoryColorId, artisanable, autoPickUp, autoPickUpEffectId, awakenable, backplatemix, changeColorEnable, changeEnchantFxId, changeLook, combatItemArg2, combatItemArg4, combatItemArg5, combatItemSubType, combineOptionValue, conversionSmallGroup, customizingString, defaultValue, dismantlable, dropEffect, dropEffectOnlyWhenMine, dropSilhouette, dropSound, dropType, dualOptionAble, enchantEnable, enchantMove, equipSound, extractLook, gambleItemGrade, gambleItemType, guildWarehouseStorable, isEnableResonanceSeal, isMaterialEquip, isPvpEquipment, isReputation, linkCardId, linkChangeColorListId, linkEquipmentExpId, linkLookInfoId, linkMasterpieceEnchantId, linkMasterpiecePassivityCategoryId, linkMasterpiecePassivityId, linkPetAdultId, linkPetOrbId, linkRawStoneId, linkSocialId, lootEffect, masterpieceBasicStatRevise, masterpieceRate, nonOwnershipItemDropEffect, obtainable, preSetEnchant, requiredGuildLevel, requiredMaxLevel, ridingUseable, searchable, seasonId, sortingNumber, styleCostumeId, unbindCount, unbindEnchant, unionVenderTradeable, usedSound, userWarehouseStorable, warehouseStorable
- ItemDecompositionData - powderCount
- ItemEquipRestriction - battleFieldId, effectiveItemTemplateId, invenPos, userClass
- ItemIconData - iconName
- ItemName - stackable
- ItemProduceRecipe - obtainable
- ItemSellList - priceRevision
- ItemToolTip - displayText, eng
- JumpGearData - abnormalityTurnoff, changeMICParamValue, designPlayRate, maxHeightRate, paramChangeDuration, resourceName
- JumpGearEffectData - absoluteRate, bChangeAbleScaleByRange, bGround, boneName, detach, isLoop, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, soundcue, stageIndex, subBoneName, subBoneName2, worldSpawn
- KeyGuide - actionTime, inputKeyValue, inputSkillValue, inputTime, needCheckCoolTime, nextStep, preDelay, prevStep, showSkillIcon, subValue
- KeyMap - command, customizable, devKey, enableOnPlayMovie, enableOnTBA, input, parameter, uiMode, when
- KeyMapLocalized - key1, key2, legacyKey
- Leaderboards - columnStringIdList, conditionTooltipId, extraTooltipId, sort, sortId, stageShow, updateIntervalSec
- LoadUI - alwaysloaded, arguments, fileName, group, isAdmin, logoutclose, posFileName, sound, x, y
- LoadingImageData - enterContinent, exitContinent, progressQuest
- LobbyBGMList - fadeTime, music
- LobbyData - aeroSetPackageName, brightness, castShadow, color, fadeIn, fadeOut, fadeOutStart, fallOffExponent, firstFrom, firstTo, flowRate, fov, from, heroTemplateId, image, inWeaponStart, innerConeAngle, location, lookAtLocation, lookAtPosition, matineeStart, minimumShow, occludeFadeIn, occludeFadeOut, occludeStart, occluderMesh, outWeaponStart, outerConeAngle, packageName, resourcePath, spawnEffectId, to, uiStart, weaponStart, whiteColor, whiteFadeIn, whiteFadeOut, width
- LobbyPCSelection - effectId, fromCamera, genderInfo, maxCharacterPerLobby, music, nameColor, overlayColor, overlayDuration, overlayPower, pathName, raceInfo, restBonusNameColor, toCamera, weaponIn
- LobbyShape - animSetShare, available, awakenClass, body, customAttachment, customFace, customHair, customHairTone, customMakeup, customSkinTone, defaultClass, defaultGender, defaultRace, eventClass, foot, hand, newClass, skills
- LowShape - animSetShare, animTree, mesh
- MagneticData - EffectStartHeight, EffectStartTime, EndAngle, EndVelocity, GravityAccel, HitEffectId, MagneticAccelExponent, MagneticEndAccel, MagneticEndTime, MagneticInhaleAccel, MagneticStartAccel, MagneticStartTime, MainEffectId, MaxDistance, MaxSpeed, MinDistance, MinSpeed, SpeedDistortion, StartAngle, StartVelocity, TrackingAccelExponent, TrackingEndTime, TrackingStartTime, accelExponent, maxScale, maxValue, minScale, minValue, offset, rotate, startX, startY, startZ
- MainMenu - conditionLevel, excludedGameModeList, iconPath, readableId, uiName
- MapDefineData - align, backgroundImage, click, fontStyle, iconId, leftMargin, markerStyle, overlayMapId, overlayMapType, overlayPosX, overlayPosY, rotation, showRequireQuestTaskId, showRequireQuestTemplateId, titleStringId, tooltipId, topMargin, txtX, txtY, width, x, y
- MapMarkerInfo - limitCount, removeTime, sparkleTime
- MarkerColorSetting - blue, green, red
- Masstiges - lastMasstigeId, tokenAcquireAllSoundId, tokenAcquireSoundId
- MaterialRepairData - materialRepairId
- MedalItemSmallIconData - iconName
- MenuList - filterId, guideStringId, startPreview
- MenuListFilterData - hideEmptyFilterOption, howToLocateItemData, howToLocateMainTypeStr, mainType, subTypeId, translateTemplateId
- MenuListFilterSubTypeData - element_1_stringId, element_2_stringId, element_3_stringId, element_4_stringId, element_5_stringId
- MiniGameRankRecorder - minPoint, result
- MirrorShape - mesh, mirrorMI
- MovieData - cannotSkip, gameFadeOutTime, isMatinee, movie
- MovieDataLocalized - logoMovie
- MovieScript - voiceCue
- MythicCraftData - enchant, materialTemplateId, randomOption, resultTemplateId, successProb
- NamePlate - additionalParticleSystem, address, attachParticle, basePos, battleFieldCommanderIcon, blue, collectionDistance, deathDistance, defaultDistance, defaultOffset, defaultSize, eliteIcon, fontSize, freeNamedIcon, genderId, gfxMovie, green, highMax, hpOffsetPos, img, itemDistance, lowMax, lowerMax, materialInstanceConstant, materialInstanceConstant2, minPos, nameViewRange, numColor, offsetPos, offsetY, packageId, particleSystem, properMax, raceId, red, slope, textColor, textureSizeX, textureSizeY, traitIconStringId, uiFunc, unionEliteIcon
- NewWorldMapData - centerPixelX, centerPixelY, floor, left, mapId, mode, showRequireQuestTaskId, showRequireQuestTemplateId, top, visibleInMap, width
- NocTanData - effectRate, effectType, fontGrade, playTime, skillIdList
- NocTanEffectData - decalEffectId, effectId, overlayEffectId
- NotifyMessageType - chatChannel, soundId, subTitle, uiId
- NpcArena - iconName
- NpcAttachEffectData - bGround, bOnlyShowPlayer, boneName, detach, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, worldSpawn
- NpcData - abnormalId, addPoint, allyShapeId, altAnimName, applyTarget, balanceType, balloonHeightOffset, battleType, bossMarker, cameraPenetratable, collideOnMove, deathNameplateHeight, deathShapeId, despawnFadeInTime, dontTurn, enemyShapeId, enemyTeamEffectId, fixable, forceDisplayMarker, forceHidden, gravity, guideEffectId, headToCameraDir, hideMarker, hideNameplate, ignoreAttr, immuneCategory, invincible, invincibleVillager, invisible, isAggressiveMonster, isDiceNpc, isFlyingNpc, isFreeNamed, isHomunculus, isIgnoreSelect, isLastHit, isNotLocationOnFloor, isRepairableSpirit, isRider, isSpirit, isVehicleEx, judgeByCylinder, markerStyle, maxAdditionalGauge, moveType, nameplateHeight, noNamePlate, npcType, oneUserRepairPerSec, ourTeamEffectId, override, partyMember, pingDurationTime, pushedByNpc, questCameraOff, repairGage, repairTryLimitUser, resetTime, resourceSize, resourceType, servantType, showAggroTarget, showBalloonAlways, showFixGage, showMapIconId, showShorttermTarget, showTargetInfo, smoothTurn, smoothTurnTime, spawnFadeInTime, speciesId, stopAfterOneSecond, stopAtDestination, unionElite, unionGuard, unionId, useAdditionalAggroEffect, useAutoTurnTime, villagerVolumeActiveRange, villagerVolumeHalfHeight, villagerVolumeInteractionDist, villagerVolumeOffset
- NpcDeathEffect - effectId
- NpcIKControl - allowRotationX, allowRotationY, allowRotationZ, animBend, bendAxis, blendInTime, blendOutTime, boneName, boneNames, defineUpAxis, down, enableFootUpDir, enableLimit, forDamageMotionBounceOnly, invertBendAxis, invertLookAtAxis, invertUpAxis, limitBasedOnRefPose, limitHeight, lookAtAxis, maxAngle, pitchMax, pitchMin, pitchSpeed, targetLocationInterpSpeed, upAxis, yawImpulse, yawMax, yawMin
- NpcInteractionData - checkAbnormality, distance, effectId, inFieldEvent, inputKey, interactOnFly, msg
- NpcInteractionSoundData - interactionSound
- NpcMovingLightData - huntingZone, resourceName
- NpcPartData - cylinderIdList, desc, destroyMIParamValue, forceFragmentAnimSync, fragmentAnim, fragmentShapeFadeoutMS, fragmentShapeId, materialName
- NpcPartEffectData - bGround, boneName, detach, partId, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, worldSpawn
- NpcSeatData - AirShipGetoffPos, aimDecalEffectId, aimTrailEffectId, boneName, bulletPower, bulletSize, cameraAttachBone, fireBone, gravity, maxRange, offset, pitchDecreaseRate, pitchDefault, realtimeBullet, referenceBone, skillsetId, soundId, userAttachBone, zoomMax, zoomMin
- NpcShaderData - blendIn, blendInExponent, blendOut, durationMillisec, hitFrom, hitParamName, hitTo, holdSpawnMi, shadow, spawnMiPostfix, weaponEffect
- NpcShape - accPart1, accPart2, accPart4, accessoryColorId1, accessoryColorId2, animSetAttach, animSetFace, animSetHair, animSetShare, animSetTail, animSetWeapon, baseRunSpeed, baseTurnSpeed, baseWalkSpeed, bodyPart, bulletId, colorVar, customAttachment, customFace, customHair, customHairTone, customMakeup, customPreset, customSkinTone, deathMagneticEffectId, facePart, footPart, hairPart, handPart, hitDecalId, hitDecalId2, hitEffectId, hitEffectId2, includeDynamicParts, lowShapeId, mesh, rule, shapeTemplate, weaponEnchantLevel, weaponPart, xoffset, yoffset
- NpcSoundData - hitRadius, hitVolume, monArmorType, monHitDamageVoice, volume
- NpcVoice - pakageNamePrefix
- OnDeathSound - bgmVolume, fadeTime, music
- OptimizeOptionData - bgDisplayDistance, bgFxDetail, characterCountLimitIndex, characterCullDistanceLimitIndex, characterShadowIndex, contentsName, displayQualityPreset, effectLODLevel, effectLODLevelInDungeon, envCaseEffect, floorCheckInterval, forceApplyOptimize, forceCriticalEffectId, forceHitEffectId, frame, frequencyOfHitSound, groundDetail, lowShapeUserThreshold, maxUserCountForHitEffect, orderId, postProcessQuality, skipAfterImage, skipCastDynamicShadowNpc, skipDamageMotion, skipFootIk, skipHitBloodEffect, skipHitOverlay, skipWeaponEffect, skipWeaponTrailEffect, useAdditionalOptimize, useLowLighting
- OptionRecommendation - whenUseful
- OverlayEffects - blendIn, blendOut, color, displayTime, map
- OverrideMovingAnimationData - backStepSpeedRate, backwardAnim, forwardAnim, leftBackwardAnim, leftForwardAnim, leftwardAnim, rightBackwardAnim, rightForwardAnim, rightwardAnim, standAnim
- PCCustomizePreset - body, color, foot, fov, hand, isPremium, maxPitch, maxTilt, maxZoom, minPitch, minTilt, minZoom, partId, resource, rotateExp, rotateSpeed, scaleX, scaleY, specColor, translationX, translationY, zoomExp, zoomSpeed
- PCCustomizeRecommendation - attachment, face, hair, hairTone, makeup, skinTone, sliderId
- PCDamage - pcHitDamageVoice
- PackageExport - applyPackagePath, b, dirLight, exportSkeletalMesh, exportStaticMesh, exportTextureTGA, filter, fov, g, marginPercent, path, pitch, r, roll, sampleCount, seperatePackagePath, skeletalMesh, skyLight, staticMesh, width, yaw
- PadButtonMap - command, customizable, input, key1, key2, parameter, uiMode, when
- PartsData - allowBreastTransform, attachBone, attachBoneName, bHideArmorPart, bHideEarPart, bHideTail, bUseUpdoHair, brightnessFactor, colorVar, cstmMap, diffuseMap, emitter, hideExceptionAccIds, hideParts, linkedHairPartId, material, mesh, normalMap, pairPartId, physics, slot, specularMap, subType, updoHair
- PartsNameDef - attAniGrade, meshPackageName, resourceGradeGroup, resourceGradeStr, resourceNameType, uniclass, variationStr
- PartsSoundData - armorSound, fallDownSound, rustleSound
- PartySetting - inputMaxChar, strId
- PassiveStatsDefine - conditionId, mainStringId, state, typeId, valueType
- Passivity - isHidePassive, mySkillCategory, passivityChangeId, passivityTypeOnTBA, prevPassivityId, targetSpeciesId
- PassivityIconData - iconName, passivityId
- PcFigureDefine - boneName, invertPosX, invertPosY, invertPosZ, invertRotX, invertRotY, invertRotZ, invertScaleX, invertScaleY, invertScaleZ, onPosX, onPosY, onPosZ, onRotX, onRotY, onRotZ, onScaleX, onScaleY, onScaleZ, partId, sliderId, strIdBase, val0, val1
- PcFigureExDefine - boneName, invertPosX, invertPosY, invertPosZ, invertRotX, invertRotY, invertRotZ, invertScaleX, invertScaleY, invertScaleZ, onPosX, onPosY, onPosZ, onScaleX, onScaleY, onScaleZ, partId, sliderId, strIdBase, use, val0, val1, version
- PcFigureExTransformData - expressionType, negativeTransform, operator, positiveTransform, saveType, sliderId
- PegasusData - anim, animLooping, animNotPending, cameraOffsetZ, defaultAnim, effectId, effectOnRider, hideRider, highwayEnd, highwayStart, lockCameraRotation, micParam, micValue, onlyOtherUser, saddle, setCameraFOV, showPegasus, showRider, spawnEffectId, unlockCameraRotation, warpAnim
- PegasusPaths - inDungeon, state, stateCount
- PetData - durability, maxOrbSlot, unionPet
- PetIncubation - profNeeded, resultGradeLowerLimit
- Petition - contentStringId, detail, length, localize, nameStringId, useLocalize, useTerapidea
- PickItemData - mesh, startBone, typeId, userShapeId
- PixieFollowing - absoluteOffsetLoc, adjustX, adjustY, adjustZ, animTree, attachBoneName, bGround, boneName, detach, mesh, pitch, playRate, posX, posY, posZ, rescaleMethod, resource, roll, yaw
- PlayTimeEvent - playMin, resetTime
- PocketGetFilterInfo - categoryList, desc, labelStringId
- PoliticsData - addItemAmount, addItemTemplateId, behaviorPoints, behaviorPointsText, behaviorPointsTooltip, behaviorRank, behaviorRankText, behaviorRankTooltip, candidateScoreTooltip, fee, lowRankerExpectGuard, maxRate, minRate, period, requireGold, requireGuildLevel, requireGuildMember, requireItemCount, requireItemTemplateId, requireUserLevel, scoreCanGainTooltip, scoreTooltip, tooltipBallot, tooltipBattleField, tooltipGuildWar
- PoliticsItem - politicsPoint
- PostProcess - bAlwaysRender, chain, layer, material, useScreenRatio
- PostProcessEffect - from, parameterName, pattern, to
- PreloadUITexture - gpkName, textureName
- PremiumComposeGroup - composeSlot, guideText, materialType, notifyLevel, refTemplateId, resultAllUse, rewardComposeType, textA, textB, textTypeAllUse, thisTypeAllUse, titleText
- PremiumInventoryHighlightList - targetId
- PresetSlotExpend - currentSlotAmount, maxSlotAmount, needAmount
- PreviewSet - defaultZoom, fov, maxPitch, maxTilt, maxZoom, minPitch, minTilt, minZoom, rotateDelta, rotateExp, rotateSpeed, zoomDelta, zoomExp, zoomSpeed
- PromotionConfig - accomplishPoint, addPoint, critical, limit, recipeId
- PvpSystem - destroyRevision, guildWarRevision, mod, pkCompensationRate, pkConsumptionItemTemplateId, pkDeclareRange, pkSetTime, pkUpkeepTime, removeProbability, revisionRate
- QuestCompensationData - isActive, memo, policyPoint, reputationExp
- QuestDialog - voiceTypeId
- QuestFieldData - exitContinentId, exitPos, startPos
- QuestGroupList - dec
- QuestJumpGroup - groupStringId, questIdList
- QuestTaskItemIcon - backupItem, taskId
- Questscript - function_name, npc_class_name
- RandomEquipmentPassivity - combineId, subPassive
- RandomEquipmentTemplate - atkRate, balanceRate, defRate, impactRate, magicalAttackMin, physicalAttackMin
- RawStoneItems - needSameMaterial, useEquipmentType, useGambleItemGrade, useRareGrade
- ReactionData - bEnableBlendInTimeWhenNpc, blendInTime, cancelByCategory, fovAmplitude, fovFrequency, innerRadius, locAmplitudeX, locAmplitudeY, locAmplitudeZ, locFrequencyX, locFrequencyY, locFrequencyZ, loopingRate, outerRadius, parentReactionId, power, rotAmplitudeX, rotAmplitudeY, rotAmplitudeZ, rotFrequencyX, rotFrequencyY, rotFrequencyZ, shakeId, shakeRadius, startCondition, startValue, targetType, weaponStatus
- ReactionEffectData - absoluteRate, bGround, boneName, detach, pitch, playRate, posX, posY, posZ, reactionId, rescaleMethod, resource, roll, scaleX, scaleY, scaleZ, yaw
- Relax - boundaryHeight, boundaryRadius, charmEffectId, collisionCylinderHeight, collisionCylinderRadius, despawnDuration, despawnEffectId, despawnStartTime, effectMoveSpeed, effectRadius, effectStartHeight, fixedEffectId, iconTooltipId, meshName, particleEffectName_Strong, particleEffectName_Weak, skillCooltimeSpeedRate, soundStrong, soundWeak, targetEffectId, timeStopAbnormality, visible
- ReplayMovie - image
- Report - contentStringId, nameStringId
- ReputationSystem - color, hideUI, maxExp, reputationId
- ResourceSummary - distanceLoadingStart, distanceUnload, distanceVisible, emitterLoops, enableBloom, enableDOF, enableSceneEffect, enabled, filename, guid, isnull, originX, originY, timestamp, typename, zoneNumberX, zoneNumberY
- ReturnUserGuide - autoTeleportCountDownSec, period, questList, remainNumber, uiOpenPeriod
- ReverbSettings - aa, decay, decayHF, dens, diff, ref, refDel, rev, revDel, rollOff, room, roomHF
- RuneConfig - maxSlotIndex, pageNum, priceAmount, slotId
- S1ActionScriptTriggers - offsetTime, period, repeatCount, scriptId
- S1ActionScripts - aeroSet, applySkillTimeRate, blendInTime, blendTime, blink, channel, cueName, dPadTextIdList, dirType, distance, distanceLimit, effectId, enableInput, eventDialogId, from, fromTemplateId, isFinal, isOnlyPlayerTarget, isStopActionEnd, keyTextIdList, message, moveAnim, objectId, on, param, pitch, playAttachedEffect, postfix, postprocessSet, power, scriptId, showChat, style, tag, textId, to, toTemplateId, translate, unmount, visibility, visible, volume, waitAnim, xPadTextIdList, yaw
- ScenarioDungeon - achievementId, buttonTooltipId, dungeonLevel, flagIcon, flagNameId, flagTooltipId, subTitleId, titleId
- ScriptInitData - instanceid, script, valtype
- SelectCustomizingItems - iconImage, text01StringId, text02StringId, titleStringId, tooltipText0StringId, tooltipText1StringId, tooltipText2StringId, tooltipText3StringId, tooltipText4StringId, tooltipText5StringId, tooltipText6StringId, transformGroupId
- Seren - arg1, arg2, arg3, chat, color, delay, effectSound, enable, oneTime, randomMsgInterval, serenLifeTime, serenMsg, serenName, tutorialMsg
- SerenException - arg1
- ServantAdventureCompensation - bagName, itembagGrade, memo, probability
- ServantAdventureField - continent, criticalCompensation, defaultCompensation, defaultSuccessTime, energyDecrease, hideField, image, servantGrade, servantMaxLevel, servantMinLevel, stringid, territoryGroup
- ServantConfig - defaultZoom, enable, energyRate, fatigueStep, fov, fromServantType, mainLevel, maxPitch, maxSize, maxTilt, maxZoom, minPitch, minTilt, minZoom, needLevel, resetItemTemplateId, rotateExp, rotateSpeed, servantId, subLevel, zoomExp, zoomSpeed
- ServantData - cameraZOffset, enableSRGB, itemLooting, mentListId, move, nearFrustumOffset, servantIconName, wearableStyleId
- ServantSkill - deletable, iconName, transferId, transferPrice, transferable, value2, value3
- ServantStorage - ButtonStringId, enterButtonStringId, viewName
- ShieldTerritory - areaName
- ShortcutSetList - checkMySkill, crossHairAimDistance, crossHairMode, isHide, needSaveIndex, replacePosOfUsedSkill, shortcutIndex, shortcutLock, shortcutMode
- SituationExpressionData - abnormalId, buff, checkInterval, delayTime, durationTime, exceptSubType, flag, haveMarker, maxDistance, maxNumber, maxValue, minDistance, minNumber, minValue, stat, taskId, tutorial
- SituationOptionData - applyPos, dataType
- SkillCameraEffectList - innerRadius, outerRadius, power, shakeId, startCondition, startValue, targetType
- SkillData - LoopRepeat, LoopRepeatTargeting, MultiInstanceShoot, abnormalityRate, abnormalityRateForPvp, acceleration, adjAtkByOwnerHp, adjustAnimToTarget, adjustLoopRepeat, aggroWhenNonOffensiveSkillHit, angle, animControlType, animMotionId, applyAttackAnimRate, areaBoxSizeX, areaBoxSizeY, areaBoxSizeZ, areaHeight, atkRatio, attachBone, attachHitRangeToSelf, attachRule, autoUse, bEnableBlendInTimeWhenNpc, bForceRotation, backDistance, backward, backwardAnim, barrierFieldId, beamEffect, blendInTime, bonusHpRate, brokenAnimSet, cameraRotationWeight, canUseOnRide, cancelPressPendingTime, changeDirProjectilePerSecToTarget, changeDirToCenter, changeDirToCenterForConsole, changeDirToPos, changeDirToPosMax, changeDirToTarget, changeDirToTargetMax, changeDirection, changeDirectionAbsolute, combinedArea, continentList, controllerPointHeightJitter, controllerPointHeightOffsetA, controllerPointHeightOffsetB, controllerPointLocRateA, controllerPointLocRateB, controllerPointSpeedMultiplierA, controllerPointSpeedMultiplierB, controllerPointWidthJitter, controllerPointWidthOffsetA, controllerPointWidthOffsetB, coolTimeResetWhenSkillCancel, correctRate, costHpRate, costStRate, costTotalHp, costTotalHpRate, costTotalMpRate, costTotalSt, createTime, crosshairRadius, crosshairRadius2, customAddScale, customFontColor, customHeight, customOffset, decreaseCoolTimeByRelax, defRatio, delay, destPointJitter, detach, disableTooltipNpcDescription, disabledSkill, dist, distRange, distance, downAccel, downTime, downVelocity, effectId, effectIncreaseRate, endAccel, endVelocity, evadeByJumping, exceptDefence, exceptObjectNpc, explodeType, firstDistance, firstDownAccel, firstUpAccel, firstUpDistance, firstUpVelocity, flyingBackDuration, flyingDirAngle, followTarget, forceLockOnTarget, forward, forwardAnim, frontCancelEndTime, handlerName, hideFromEnemy, hitEffectOnTarget, hitRangeGroupId, holdTime, holdingAnim, ignoreAttr, ignoreCollision, ignoreLos, immediateCommanderSkill, innerRadius, inventoryType, isAngerSkill, isItemSkill, isPlayArmorSound, isSelfRootSkill, istrue, itemTemplateList, keepMovingCharge, keptMovingCharge, launchByMaxTarget, left, levelOver, loopCount, loopingRate, loopingTime, magneticSpeedProportion, maxDistance, maxHeightRate, maxShowTotalAtk, maxWidth, minDistanceForMaxHeight, minimumInterval, modeChangeMethod, modeNo, mountAbnormality, movable, movingAnimName, movingAnimRate, movingDuration, mpRate, msgId, multiShoot, mustHaveTarget, mustMountFlyingVehicle, needBalance, needOtherUserCollisionCheck, needWeapon, noCorrectLocation, nocTanRate, nocTanUse, occurRate, offModeNo, onlyActive, outerRadius, overrideMovingAnimId, parameters, peakRate, perfectChargeEnd, perfectChargeStart, posX, posY, posZ, power, prepareStageId, projectileCategory, projectileShootAngle, pullEffectTime, reactionPendingType, reactionType, refItemLevel, refLeatherDmgRate, refMailDmgRate, refRobeDmgRate, refTotalAtk, relocateBackWhenCollide, resource, returnAnimName, returnAnimSet, right, rotationSpeed, scriptId, scriptNumber, servantTemplateId, shaderConditionOnPerfectChargeRange, shakeId, shakeTargetValue, shootForwardType, showHitRange, showHitRangeEx, showNextSkillTooltip, showOverlayMapTime, skillPendingType, skillPendingTypeForAutoUse, slowDownTime, spanX, spanY, speedUpRate, stRate, stackCount, startAccel, startAnimName, startAnimRate, startCondition, startStageId, startValue, startVelocity, staticHitRange, stopFollowWhenActionEnd, stopOnActionEnd, stuckTimeAfterUseSkill, successAnim, successAnimName, successAnimSet, successMp, superArmorId, targetCategory, targetToCenter, targetToGround, targetType, targetingEffectId, theLeastRank, throwEffectTime, timeOverrideLarge, timeOverrideMedium, timeOverrideSmall, timeOverrideUser, toCenterWhenNoMove, toggleOnAbnormalityIds, toggleOnType, totalStk, totalStkPvp, triggertype, unionClass, unionClassEx, unionElite, unionId, unionType, upAccel, upDistance, upTime, upVelocity, useArcaneGaugeFullToggle, useCustomColor, useForDestPos, useInterpolation, useOnSuccess, useRawTarget, useSkillWhileAirReaction, useSkillWhileBulldozer, useStGaugeFullToggle, useStage, variableMaxLoop, vehicleSupplyItemId, velocityType, waistAngleIK, waitAnim, waitAnimName, waitAnimRate, weaponScaleFrom, weaponScaleTo, weaponStatus, weight, weightFactor, widthRatio, withdrawAnim, zeroTime, zoomDistance, zoomExp
- SkillEffectData - absoluteRate, afterImageId, areaIndex, attachBone, bChangeAbleScaleByRange, bForceVisibleEffect, bGround, bOnlyShowPlayer, beamEffectId, blendInTime, blendOutTime, boneName, changeWeaponScale, criticalHitBlend, criticalHitId, despawnDelayTime, detach, direction, disappearEffectId, enemyEffectId, explodeEffectId, fixRotation, flyingEffectOnly, heroTemplateId, hideEnd, hideObject, hideStart, hitOffsetX, isNoRemoveActionEnd, magneticEffectId, magneticShotEffectId, maintainAfterImage, maxHeightRate, movingEffectId, neverSkip, overlayFx, perfectEffectId, pierceEffect, playRate, posX, posY, posZ, pullEffectId, pullEffectTime, randomId, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, stackExplodeHitBlend, stackExplodeHitId, stage, stageIndex, startBone, subBoneName, subBoneName2, successEffectId, targetingIndex, team, throwEffectTime, throwEndEffectId, useRootMotion, weaponMesh, weaponRot, weaponRotAxis, weaponScale, weaponScaleDelay, weaponScaleDuration, weaponScaleFrom, weaponScaleTo, weightFactor, worldSpawn
- SkillGetConList - awakenGrade, connectedUiPos, dontSendMsg, guildLevel, guildPoint, isActive, isPkServerOnly, learnType, prerequisiteActiveSkills, prerequisitePassiveSkills, prevSkillId, prevSkillOverride, uiLevel, uiPos
- SkillHotKeyData - activeCondition, customNextCategoryId, delay, dontShowDuringCooltime, forStandUp, nextSkillCategoryId, onlyCombatState, startSkillCategoryId, userCustom
- SkillIconData - iconName
- SkillPolishingData - basicSkillDescUIId, effectId, intervalLevel, levelUpEffectId, maxExp, minExp, mpCautionMsgUIId, requiredSkillDescUIId, shaderPassiveTypes, startLevel, tabCount, tabTooltipUIId, tooltipTitleColorUIId, underLevelDescUIId, unlockButtonStringUIId, upgradeButtonStringUIId
- SkillPolishingList - isIncreaseMpCost, requiredSkillId, sortIdx
- SkillSoundData - areaIndex, isPlayArmorSound, soundcue, stage, stageIndex, targetingIndex, volume
- SkillToolTipChain - nextSkillCategoryId
- SlashCommand - adminOnly, alias, autofillupparam, canUseWhenPolymorph, command, excludedGameModeList, paramCount, useChatInteractionMenu, useInteractionMenu, usePartyInteractionMenu
- SmartQueryData - body, compare, earring, extractLevel, feet, hand, itemLevel, necklace, ring, wearable
- SocialData - animNameEnd, animNameStart, applyFootIK, equipWeapon, isLooping, keepPlayWhenPartsChanged, limitedClass, limitedEquipItem, limitedGender, limitedRace, mountedUserSocial, registerWord, syncMotion, toolId, vehicleSocialMotion
- StackAttendanceEvent - buttonToolTip_1, notReceived, received, resetHourString, tooltipAttended, tooltipNotAttended
- StatueData - nameFontColor, nameFontSize, resourceName, statueType, stopMotionTime
- StormEffectData - distance, downAcc, downRotate, downSpeed, fluctuation, fluctuationDuration, fluctuationRate, fluctuationRotate, upAcc, upRotate, upSpeed
- StrSheet_AccountBenefit - hideCoolTime, showLeftTimeOver1Year
- StrSheet_ActPoint - desc, readableId, showWhenDeactive
- StrSheet_AdminTool - readableId
- StrSheet_BFInfoBoard - width
- StrSheet_Card - tooltip1, tooltip2
- StrSheet_ChatChannelName - shortcuts
- StrSheet_ClassEnhanceEffect - innerName
- StrSheet_Creature - creatureSize
- StrSheet_Crest - skillName
- StrSheet_DamageMeter - readableId
- StrSheet_Dungeon - styleId
- StrSheet_DungeonMatching - readableId
- StrSheet_DungeonRank - msg, msgOnScreen, styleId
- StrSheet_EpPerkData - arg1, arg2, arg3, arg4, uiString1, uiString2, uiString3, uiString4
- StrSheet_Field - styleId
- StrSheet_GameStat - readableId
- StrSheet_Guild - readableId
- StrSheet_GuildCoOpDungeonInfo - bossName, guildCoOpBossFeature, npcLocation
- StrSheet_GuildCoOpWindow - readableId
- StrSheet_HeroSkin - attackDistance, classConcept, heroStoryDescription, heroStoryTitle
- StrSheet_HuntingZoneEventType - readableId
- StrSheet_InGameStore - readableId
- StrSheet_Masstige - readableId
- StrSheet_MonsterBehavior - existTime, msg, msgOnScreen, onlyBalloon, styleId
- StrSheet_Option - readableId
- StrSheet_Party - readableId
- StrSheet_PetitionTitle - readableId
- StrSheet_ServantAdventure - readableId
- StrSheet_SkillPolishingEffect - abilityItem1, abilityItem1Value, abilityItem2, abilityItem2Value, abilityItem3, iconName, innerName
- StrSheet_SkillWindowPopUp - tip
- StrSheet_SlashCommand - alias, interactionMenuName
- StrSheet_SystemMessage - chatChannel, delayTime, displayChat, effect, existTime, readableId, sound, style
- StrSheet_TBACommon - readableId
- Strsheet_ServantAdventureCompensation - mentListId
- StyleCostumeData - bodyLookInfoId, feetLookInfoId, handLookInfoId
- StyleEffectItemData - soundId, styleFxId
- StyleFootPrintFxData - layerId, posX, posY, posZ, position, probability, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, styleFxId
- StyleShopMotionList - socialId, toggle
- StyleShopSetting - enable, iconId, iconStr, visible
- StyleShopSound - desc
- SuperArmorEffect - additionalHitEffectId, b, canOverlapped, criticalHitEffect, downTime, g, hitEffectId, minimumInterval, power, r, slowDownTime, target, upTime, zeroTime
- Support - contentStringId, nameStringId
- SystemMessageKeywordStyle - color, digitgrouping
- SystemMessageStyle - argument, blink, color, existTime, single
- SystemOption - accel, defaultForNewbie, distance, key, targetFPS, uiName, velocity
- TBAChatClientConfigData - autoInputChange, color, defaultInputChannel, fontSize, high, includeChannels, includeGroups, low, makeNameLink, maxExposeSec, maxLength, minExposeSec, msgColor, opacity, partyAutoInputChange, showChannelName, static, useHtml, userColor, width
- TBAPadButtonMap - command, customizable, enableOnTBA, input, key1, key2, parameter, uiMode, when
- TBARankConfigData - testMatchCount
- TBARankData - minPoint, rewardItemTemplate, rewardItemTemplateAmount
- TBASelectModeListData - battleFieldDataId, nameString, rankFlag
- TaskDef - hasJournalScript, huntingZoneIdMax, huntingZoneIdMin, in, journalScript, out, territoryIdMax, territoryIdMin, values
- TeleportTerritory - areaName
- TerritoryData - ai, autoRespawn, canGetBuff, delaySpawnTimeWhenWorldStart, friendOfPlayer, jumpGearId, motionId, randomSocial, socialDuration
- TexturedFonts - code, digit, kerning, sizeX, sizeY, textureRes, u1, u2, v1, v2
- TooltipFormat - ableStyle, ableTextId, abnormalAResId, abnormalBResId, abnormalCResId, accessoryTextId, accomplishedTextId, alreadyLearnedId, appliedTextId, armorTextId, attackSpeedId, axeDefId, balanceId, belongingItemTextId, belongingItemToEquipTextId, belongingStyle, bottomId, boundaryBar, breastTransformTextId, buttonGuideStyle, canEquipOverlappedId, cannotEquipOverlappedId, castleId, categoryTextId, changeLookTextId, characterTypeStrId, classKeywordId, collectionTypeStrId, coloringRemainDayTextId, coloringRemainHourTextId, coloringRemainMinuteTextId, coloringTextId, coloringUnlimitTextId, countAbleStyle, countAbleTextId, crestTextStyle, crestTextStyleEx, criticalPowerRateId, criticalRegisterId, criticalStrId, decreasePassivityStyle, defaultTextId, defenceId, descTextId, destroyOnDeadKeywordId, disableColoringByLookChangedTextId, disableGoodOptionStyle, disableMediateTextId, disableOptionStyle, disableStyle, disableTextId, disableTradeBrokerTextId, disapprovalStyle, enableCountTradeBrokerTextId, enableToLearnId, enableTradeBrokerTextId, enablecarveTextId, enchantAdjustmentTextId, enchantAwakenTextId, enchantBoosterAdjustmentTextId, enchantCompleteTextId, enchantMasterpieceTextId, enchantPassivityStringId, enchantStyle, enchantTextId, equalStyle, equipedStyle, equipedTextId, extractLookTextId, fishingTypeStrId, fixedOutputTextId, genderKeywordId, goodOptionStyle, gradeTextId, hpIncreaseId, hpTextId, impactId, increasePassivityStyle, infiniteItemInfoId, infiniteItemTitleId, instantCastId, invalidTermStyle, itemLevelId, lessThanStyle, limitTextId, lookChangedTextId, magicalTextId, masterpieceTextId, maxAttackId, maxLevelTextId, maxMaxLevelTextId, maxSlotId, mergeInfoId, middleId, minLevelTextId, monsterTypeStrId, moreThanStyle, mpAbsorbId, mpIncreaseId, mpTextId, noDataMsgId, normalTitleId, nullCristalResource, nullOrbResource, onlyForPCBangTextId, optionStyle, panoramaTypeStrId, pcBangStyle, personalGradeTextId, physicalTextId, raceKeywordId, randomOutputTextId, rangeId, rankTextId, rareGrade0_StrId, rareGrade0_Style, rareGrade1_StrId, rareGrade1_Style, rareGrade2_StrId, rareGrade2_Style, rareGrade3_StrId, rareGrade3_Style, rareGrade4_StrId, rareGrade4_Style, rareGradeStyle0, rareGradeStyle1, rareGradeStyle2, rareGradeStyle3, rareGradeStyle4, rareGradeStyle9, reactionRegistId, reactionStrId, registeredTextId, remainTimeId, requireCountStrId, runSpeedId, sealItemOnLootTextId, sealItemToEquipTextId, sealedStyle, sealedTextId, sealwithIdentifyTextId, secondCharId, sellPriceTextId, sellStoreTextId, setItemStyle, setTextId, storeOnGuildWarehouseTextId, storeOnUserWarehouseTextId, storeOnWarehouseTextId, strengthId, strengthStyle, subTitleStyle, text, textId, textStyle, titleId, titleStyle, totalTimeId, tradePriceTextId, unAccomplishedTextId, unbindCountTextId, undecomposableTextId, unequipedStyle, unequipedTextId, unidentifiedLimitTextId, unidentifiedMsgId, unidentifiedTextId, uniqueEquipLimitTextId, unitId, untradableTextId, validTermStyle, vehicleTypeStrId, wallId, weaponTextId, wrongConditionStyle
- Tooltipstyle - color, fontSize
- TradeBrokerCategory - desc
- TradeBrokerSetting - defaultValue
- TrialAccount - bodyStr, buttonStr, delayTime, movieId, popupId, raf, titleStr
- TutorialData - achievementId, bfCheckSide, delayTime, dungeonContinentId, event, image, imageId, initContinentId, initLevel, initPos, reputationId, show, showDuration, showHelpWindow, taskId, tutorialEffectId
- UIDefaultData - param0, param1
- UISoundEffectData - resource
- UIState - climb, fall, horse, move, process, shuttle, swim, vehicleEx
- UITextureSizeTable - width
- UnarmedWeaponOffsetCustomizeList - offsetX, offsetY, offsetZ, pitch, roll, scaleX, scaleY, scaleZ, weaponMeshName, yaw
- UnifyShapeData - backStyleItemId, bodyItemId, bodyStyleItemId, effectStyleItemId, faceStyleItemId, feetItemId, hairStyleItemId, handItemId, underwearItemId, weaponItemId, weaponStyleItemId
- UserAttachEffectData - bAccessById, bGround, bHideWithSkeleton, boneName, detach, playRate, posX, posY, posZ, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, worldSpawn
- UserData - criticalBonus, deathNameplateHeight, heightWhenClimbing, lv, maxAdditionalGauge, maxContinuousHit, nameplateHeight, recoveryStartTime
- UserIKControl - allowRotationX, allowRotationY, allowRotationZ, bendAxis, blendInTime, blendOutTime, boneName, boneNameL, boneNameR, boneNames, defineUpAxis, down, enableFootUpDir, enableLimit, forDamageMotionBounceOnly, invertBendAxis, invertLookAtAxis, invertUpAxis, limitBasedOnRefPose, limitHeight, lookAtAxis, maxAngle, maxAngleVariation, maxTargetRadius, minAngleVariation, minTargetRadius, pitchMax, pitchMin, pitchSpeed, targetLocationInterpSpeed, targetRangeAngle, upAxis, yawImpulse, yawMax, yawMin
- UserInUse - inUse
- UserShaderData - blendIn, blendOut, blendValueInOverlay, body, hair, head, keepPreviousEquipment, namePlate, shadow, trans, turnOffPartsParticle, useOnlyWeaponMaterial, weaponEffect, weaponShader1, weaponShader2
- UserShape - baseRunSpeed, baseUnarmedRunSpeed, bodyFxSize, branchStartBoneName, defaultBody, defaultFoot, defaultHand, defaultWeapon, hitEffectId, hitEffectId2
- UserToolData - boneL, boneR, meshL, meshR, scaleL, scaleR
- VIPBenefit - levelUpStr, nameString, nextPageStr, prevPageStr
- VIPShop - ableVipLevel, maxUserReset
- VIPStoreAvatar - adminStringSize, args, boringInterval, multiClickActivatePercent, multiClickCount
- VIPSystem - dungeonOpenLevel, iconGrade, maxGrade, rewardOpenLevel, shopOpenLevel, totalExp, vipDungeon
- VehicleData - animTypeName, defaultLogoRes, defaultSpecularMap, disableJump, enablePhysics, flyChangeDirectionSound, flyRider, flyingDataId, groundBoostId, hiddenLoad, hideRider, hideWeapon, isTransFormAndVisible, isTransFormVehicle, mountAngle, mountDistance, mountZ, riderAttachedEffectId, riderDescentAnimName, riderDespawnEffectId, riderFastAnimName, riderSpawnEffectId, riderWaitJumpAnimName, rotX, rotY, rotZ, saddle, scaleX, scaleY, scaleZ, skillSetId, slot, spawnEffectId, useUnarmedRun
- VehicleExSoundData - rotateBlockSound, rotateSound
- VehicleSkillIconData - iconName
- VideoOption - bDrawCloud, bDrawSkyMesh, bEnvCaseEffect, bLowEndLighting, bShowPostprocess, bUseFXAA, bUseFrameRateOptimize, bUseWeaponEnchantOptimize, bgDetail, bgDistance, bgFxDetail, bgFxDist, chDetail, chDistance, chNumLimit, chShadow, clientLOD, clientLODInDungeon, cullDist, d1, d2, distRatio, fakeShInD1, fakeShInD2, gameFxDist, idx, lodBias, lodDistRatio, nEffectCountLimitNum, nNPCCountLimitNum, nShadowLimitCharNum, nUserSpawnLimitNum, numLimit, opacity, opacityMax, opacityMin, person, postprocess, radiusRatio, realSh, realtimeOptimize, skyDetail, textureResolution
- VillagerDialog - endSocial, voiceTypeId
- VillagerMenu - guideEffectId
- VoiceCustomize - extra, sample, useItemTemplateId
- VoiceScriptTypes - voiceSound
- WarMusicData - fadeTime, minPlayTime, mode, soundQue
- WeakPointEffectAttachBoneList - huntingZone
- WeakPointEffectData - abnormalityIcon, appearWeakCue, bForceVisibleEffect, bGround, depth, detach, explodeCue, explodeType, fixRotation, playRate, posX, posY, posZ, preCountFxMaintain, rescaleMethod, resource, rotX, rotY, rotZ, scaleX, scaleY, scaleZ, soundcue, targetOn, useStackUIOnGage, volume, weakPointCount, worldSpawn
- WeaponData - armingFxId, boneL, boneR, bulletId, diffuseMap, disArmingFxId, enchantFxId, isSkeletalMesh, materialParamId, meshL, meshR, normalMap, offsetL, offsetR, scaleL, scaleR, specularMap, unarmedMeshL, unarmedMeshR, unarmedSocketL, unarmedSocketR, weaponFxId
- WeaponFx - deco1, deco2, flame, fxBoneName, fxOffset, fxPlayRate, fxResource, fxRotate, fxScale, glow, spark, weaponPosition, weaponStatus
- WeaponMaterialParam - lowerEnchantLevel, materialId, paramName, paramType, scalarParam, upperEnchantLevel, vectorParam
- WeaponSoundData - chargeSound, weaponOffSound, weaponOnSound, weaponSound
- WeaponStatusConfig - defaultInWeaponDurationTime, defaultOutWeaponDurationTime, inWeaponDurationTime, outWeaponDurationTime
- WorkObjectData - keyItemAmount, keyItemId, nameplateHeight, volumeActiveHalfHeight, volumeActiveRange
- WorkObjectShape - animTree, effect, mesh, resourceSize, resourceType, transitionAnim, waitAnim
- WorldData - abnormalityStack, activated, activeRange, activeVolumeHeight, airFriction, antiReactionAdjForGrade, archer, areaName, arriveDistanceThreshold, assassin, autoInteractionDist, autoLogoutTimeInLobby, autoLogoutTimeInWorld, berserker, climbingSpeed, collideInDarkRift, collideInRaid, countDownSec, decreaseRatio, defaultCancelTime, deletePeriod, dimConditionValue, distance, downAcc, downRotate, downSpeed, easyMax, effectOnSucess, effectScale, elementalist, engineer, entryMsgId, entryMsgTime, expNeeded, fallingAngle, fallingDamageHeight, fallingLandingMotionHeight, fallingSpeed, fallingStartHeight, fighter, fluctuation, fluctuationRate, fluctuationRotate, focusUILimitNum, giveupFollowDistanceThreshold, glaiver, hardMax, hzId, inaccessibleDistanceForLarge, initAcc, initVel, interactionDist, isChooseDungeonMode, jumpDuration, jumpFallingStartHeight, jumpHeight, lancer, latestSeasonId, levelupMinStatistics, linkWeaponEnchantLevel, maxContinuousOpenNumberGachabox, maxFollowDistanceThreshold, maxST, maxTabCount, maxTeleportPosCount, menuId, minFollowDistanceThreshold, movingDefenceForwardSpeed, movingDefenceMaxRotationAngle, normalMax, noticeSoundId, numberOver, percent, periodSecondBeforeBlink, promotionMemo, rangeStep, sec, seconds, showTCatInInventory, skillDamageTypeDefenceConst, slayer, socialOnFail, socialOnProgress, socialOnSuccess, sorcerer, soulless, soundCue, stDecreaseTime, target, territoryId, thresholdSpeed, upAcc, upRotate, upSpeed, updateInterval, url, useAngle, useInGameStoreCoin, warrior, whisperSoundId
- WorldMapMarkerStyle - abledScale, depth, leftMargin, mouseOverResource, resource, resourceScale, rollover, topMargin
- WorldProfile - continent
