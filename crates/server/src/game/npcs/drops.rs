// SPDX-License-Identifier: AGPL-3.0-only
use super::{
    loot::{likelier, loot_class},
    *,
};

impl LootDrop {
    /// How a client sees it: with the time its owners still have it for themselves, and `falling`
    /// or lying there already.
    fn spawn_packet(&self, now: Instant, falling: bool) -> S_SPAWN_DROPITEM {
        let owners = self.owners.players.iter().map(|&owner| DropItemOwner {
            PlayerId: owner as u32,
        });
        S_SPAWN_DROPITEM {
            Owners: owners.collect(),
            OwnerName: self.owner_name.clone(),
            GameId: self.game_id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Item: self.item_id,
            Amount: self.amount,
            Expiry: self
                .reserved_until
                .saturating_duration_since(now)
                .as_millis() as i32,
            Explode: falling,
            Source: self.source,
            ..Default::default()
        }
    }
}

impl NpcRegistry {
    pub fn spawn_loot(
        &mut self,
        source_npc: u64,
        xyz: [f32; 3],
        scene: &crate::world::KillScene,
        killer_name: &str,
        (template, gap): (&NpcTemplate, tera_assets::LevelGap),
    ) -> io::Result<Vec<Vec<u8>>> {
        let crate::world::KillScene {
            space,
            finders: owners,
            loot_chance: chance,
            reward,
            fighters,
            ..
        } = scene;
        // Who took only a part of the HP finds things as much less often.
        let part = reward.loot;
        let gap = tera_assets::LevelGap {
            gold: gap.gold * part,
            items: gap.items * part,
            ..gap
        };
        let (space, chance) = (*space, *chance);
        if owners.players.is_empty() {
            return Ok(Vec::new());
        }
        let mut to_spawn: Vec<(u32, i32, [f32; 3])> = Vec::new();
        if let Some(rules) = &template.loot {
            for rule in rules {
                if rule.item_id == 0 || rule.min_amount <= 0 || rule.max_amount < rule.min_amount {
                    continue;
                }
                let roll = (self.next_rand() % 10_000) as u32;
                let gold = rule.item_id == GOLD_ITEM_ID;
                let likely = likelier(rule.chance_basis_points, chance, gold);
                if roll >= (f64::from(likely) * part) as u32 {
                    continue;
                }
                let span = (rule.max_amount - rule.min_amount + 1) as u64;
                let amount = rule.min_amount + (self.next_rand() % span) as i32;
                to_spawn.push((rule.item_id, amount, [xyz[0] + 20.0, xyz[1], xyz[2]]));
            }
        } else {
            let class = loot_class(fighters, || self.next_rand());
            let own = template.class_loot.iter();
            let own = own.filter(|(of, _)| Some(*of) == class);
            let bags = template.loot_bags.iter().chain(own.map(|(_, bag)| bag));
            let rolled = roll_loot_bags(bags, (gap, chance), || self.next_rand());
            for (index, (item_id, amount)) in rolled.into_iter().enumerate() {
                // Spread the drops around the corpse so they do not stack on one spot.
                let angle = index as f32 * 1.8;
                let offset = [
                    xyz[0] + 24.0 * angle.cos(),
                    xyz[1] + 24.0 * angle.sin(),
                    xyz[2],
                ];
                to_spawn.push((item_id, amount, offset));
            }
        }
        to_spawn
            .into_iter()
            .map(|(item_id, amount, place)| {
                let whose = (owners, killer_name);
                self.place_drop(space, place, whose, (item_id, amount), source_npc)
            })
            .collect()
    }

    /// Places `amount` of `item` on the ground at `xyz` as a drop of `owners`, let fall by the
    /// creature `source` (0 for none); returns the spawn frame for the space.
    pub fn place_drop(
        &mut self,
        space: WorldSpace,
        xyz: [f32; 3],
        (owners, owner_name): (&DropOwners, &str),
        (item_id, amount): (u32, i32),
        source: u64,
    ) -> io::Result<Vec<u8>> {
        let Some(&owner) = owners.players.first() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let now = Instant::now();
        let items = self.catalog.as_ref().map(|catalog| &catalog.items);
        let binds = items.is_some_and(|items| items.binds_on_pickup(item_id));
        let (lies, reserved) = tera_assets::drop_times(item_id, binds);
        let drop = LootDrop {
            game_id: NEXT_DROP_ID.fetch_add(1, Ordering::Relaxed),
            space,
            item_id,
            amount,
            xyz,
            owners: owners.clone(),
            owner_name: owner_name.to_string(),
            owner_game_id: game_id(owner),
            source,
            reserved_until: now + Duration::from_secs_f64(reserved),
            expires_at: now + Duration::from_secs_f64(lies),
            binds,
        };
        let frame = drop.spawn_packet(now, true).encode();
        self.drops.insert(drop.game_id, drop);
        frame
    }

    /// The drops lying in `space`, for a player who has just come.
    pub fn drops_in(&self, space: WorldSpace) -> io::Result<Vec<Vec<u8>>> {
        let now = Instant::now();
        let there = self.drops.values().filter(|drop| drop.space == space);
        there
            .map(|drop| drop.spawn_packet(now, false).encode())
            .collect()
    }

    pub fn claim_drop(
        &mut self,
        space: WorldSpace,
        drop_id: u64,
        looter_char_id: i32,
        looter_xyz: [f32; 3],
    ) -> Option<LootDrop> {
        let drop = self.drops.get(&drop_id)?;
        if drop.space != space
            || dist_sq_3d(drop.xyz, looter_xyz) > (constant("loot_distance") as f32).powi(2)
        {
            return None;
        }
        if !drop.owners.players.contains(&looter_char_id) && Instant::now() < drop.reserved_until {
            return None;
        }
        self.drops.remove(&drop_id)
    }

    /// Where a drop lies that is still there.
    pub fn drop_place(&self, space: WorldSpace, drop_id: u64) -> Option<[f32; 3]> {
        let drop = self.drops.get(&drop_id)?;
        (drop.space == space).then_some(drop.xyz)
    }

    /// The drop nearest to `from` that lies within `range` of the player `owner` at `xyz`, that
    /// it may take and that is `wanted`.
    pub fn nearest_drop(
        &self,
        space: WorldSpace,
        (owner, xyz, range): (i32, [f32; 3], f32),
        from: [f32; 3],
        wanted: impl Fn(&LootDrop) -> bool,
    ) -> Option<(u64, [f32; 3])> {
        let now = Instant::now();
        let near = self.drops.values().filter(|drop| {
            drop.space == space
                && dist_sq_3d(drop.xyz, xyz) <= range * range
                && (drop.owners.players.contains(&owner) || now >= drop.reserved_until)
                && wanted(drop)
        });
        let nearest =
            near.min_by(|a, b| dist_sq_3d(a.xyz, from).total_cmp(&dist_sq_3d(b.xyz, from)));
        nearest.map(|drop| (drop.game_id, drop.xyz))
    }

    /// Puts back a drop whose pickup failed (full bag, storage error), so it can still be
    /// looted. A claimed drop is out of the registry while its grant runs, which keeps a
    /// second looter from taking it at the same time.
    pub fn restore_drop(&mut self, drop: LootDrop) {
        self.drops.entry(drop.game_id).or_insert(drop);
    }
}
