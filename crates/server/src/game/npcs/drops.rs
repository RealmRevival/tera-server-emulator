// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl NpcRegistry {
    pub fn spawn_loot(
        &mut self,
        space: WorldSpace,
        source_npc: u64,
        xyz: [f32; 3],
        owners: &DropOwners,
        killer_name: &str,
        template: &NpcTemplate,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(&killer_char_id) = owners.players.first() else {
            return Ok(Vec::new());
        };
        let mut to_spawn: Vec<(u32, i32, [f32; 3])> = Vec::new();
        if let Some(rules) = &template.loot {
            for rule in rules {
                if rule.item_id == 0 || rule.min_amount <= 0 || rule.max_amount < rule.min_amount {
                    continue;
                }
                let roll = (self.next_rand() % 10_000) as u32;
                if roll >= rule.chance_basis_points {
                    continue;
                }
                let span = (rule.max_amount - rule.min_amount + 1) as u64;
                let amount = rule.min_amount + (self.next_rand() % span) as i32;
                to_spawn.push((rule.item_id, amount, [xyz[0] + 20.0, xyz[1], xyz[2]]));
            }
        } else {
            let rolled = roll_loot_bags(&template.loot_bags, || self.next_rand());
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
        let now = Instant::now();
        let owner_gid = game_id(killer_char_id);
        let mut frames = Vec::with_capacity(to_spawn.len());
        for (item_id, amount, pos) in to_spawn {
            let drop_id = NEXT_DROP_ID.fetch_add(1, Ordering::Relaxed);
            self.drops.insert(
                drop_id,
                LootDrop {
                    game_id: drop_id,
                    space,
                    item_id,
                    amount,
                    xyz: pos,
                    owners: owners.clone(),
                    owner_game_id: owner_gid,
                    reserved_until: now + Duration::from_secs_f64(constant("loot_ownership_sec")),
                    expires_at: now + Duration::from_secs_f64(constant("loot_despawn_sec")),
                },
            );
            frames.push(
                S_SPAWN_DROPITEM {
                    Owners: owners
                        .players
                        .iter()
                        .map(|&owner| DropItemOwner {
                            PlayerId: owner as u32,
                        })
                        .collect(),
                    OwnerName: killer_name.to_string(),
                    GameId: drop_id,
                    X: pos[0],
                    Y: pos[1],
                    Z: pos[2],
                    Item: item_id,
                    Amount: amount,
                    Expiry: 60_000,
                    Explode: true,
                    Source: source_npc,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        Ok(frames)
    }

    /// Places `amount` of `item` on the ground at `xyz` as a drop of `owners` (`dropitem`);
    /// returns the spawn frame for the space.
    pub fn gm_drop(
        &mut self,
        space: WorldSpace,
        xyz: [f32; 3],
        (owners, owner_name): (&DropOwners, &str),
        (item_id, amount): (u32, i32),
    ) -> io::Result<Vec<u8>> {
        let Some(&owner) = owners.players.first() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let now = Instant::now();
        let drop_id = NEXT_DROP_ID.fetch_add(1, Ordering::Relaxed);
        self.drops.insert(
            drop_id,
            LootDrop {
                game_id: drop_id,
                space,
                item_id,
                amount,
                xyz,
                owners: owners.clone(),
                owner_game_id: game_id(owner),
                reserved_until: now + Duration::from_secs_f64(constant("loot_ownership_sec")),
                expires_at: now + Duration::from_secs_f64(constant("loot_despawn_sec")),
            },
        );
        S_SPAWN_DROPITEM {
            Owners: owners
                .players
                .iter()
                .map(|&owner| DropItemOwner {
                    PlayerId: owner as u32,
                })
                .collect(),
            OwnerName: owner_name.to_string(),
            GameId: drop_id,
            X: xyz[0],
            Y: xyz[1],
            Z: xyz[2],
            Item: item_id,
            Amount: amount,
            Expiry: 60_000,
            Explode: true,
            ..Default::default()
        }
        .encode()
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
