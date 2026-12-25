// SPDX-License-Identifier: AGPL-3.0-only
use std::io::{self, ErrorKind};
mod map;
pub mod sysmsg;
pub use map::OpcodeMap;
include!(concat!(env!("OUT_DIR"), "/opcode.rs"));
pub mod wire;

#[allow(non_camel_case_types, non_snake_case, unused_variables, clippy::all)]
pub mod packets {
    use super::{opcode, wire::*};
    use std::io;
    include!(concat!(env!("OUT_DIR"), "/packets.rs"));

    #[cfg(test)]
    fn check<P: Packet + Default>(bytes: &[u8], default: bool) {
        let value = P::decode(bytes).unwrap();
        assert_eq!(value.encode().unwrap(), bytes, "opcode {}", P::OPCODE);
        if default {
            assert_eq!(
                P::default().encode().unwrap(),
                bytes,
                "opcode {}",
                P::OPCODE
            );
        }
    }

    #[test]
    fn schema_vectors() {
        // The golden vectors pair a default and a populated encoding in opcode order.
        for (i, line) in include_str!("../tests/schema-vectors.hex")
            .lines()
            .enumerate()
        {
            let bytes = (0..line.len())
                .step_by(2)
                .map(|p| u8::from_str_radix(&line[p..p + 2], 16).unwrap())
                .collect::<Vec<_>>();
            check_fixture(&bytes, i % 2 == 0);
        }
    }

    #[test]
    fn gf_reaction_and_abnormality_tooltip_vectors() {
        let notify = [
            24, 0, 0x76, 0xd4, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, 0, 0, 0x80, 0x3f, 0,
            0, 0, 0xc0, 0, 0, 0x40, 0x40,
        ];
        let decoded = C_NOTIFY_LOCATION_IN_REACTION::decode(&notify).unwrap();
        assert_eq!(decoded.BehaviorId, 0x0102_0304_0506_0708);
        assert_eq!([decoded.X, decoded.Y, decoded.Z], [1.0, -2.0, 3.0]);
        assert_eq!(decoded.encode().unwrap(), notify);

        let update = [
            32, 0, 0x2a, 0xa9, 0x01, 0, 0, 0, 0x02, 0, 0, 0, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03,
            0x02, 0x01, 0, 0, 0x80, 0x3f, 0, 0, 0, 0xc0, 0, 0, 0x40, 0x40,
        ];
        let decoded = C_UPDATE_REACTION_POS::decode(&update).unwrap();
        assert_eq!((decoded.Sequence, decoded.Checksum), (1, 2));
        assert_eq!(decoded.BehaviorId, 0x0102_0304_0506_0708);
        assert_eq!([decoded.X, decoded.Y, decoded.Z], [1.0, -2.0, 3.0]);
        assert_eq!(decoded.encode().unwrap(), update);

        let tooltip = [
            32, 0, 0xc8, 0x8c, 1, 0, 20, 0, 8, 7, 6, 5, 4, 3, 2, 1, 23, 0, 0, 0, 20, 0, 0, 0, 25,
            0, 0, 0, 0, 0, 0xf0, 0x41,
        ];
        let decoded = S_ABNORMALITY_TOOLTIP_VALUE::decode(&tooltip).unwrap();
        assert_eq!((decoded.Target, decoded.Id), (0x0102_0304_0506_0708, 23));
        assert_eq!(
            (decoded.Values[0].Type, decoded.Values[0].Value),
            (25, 30.0)
        );
        assert_eq!(decoded.encode().unwrap(), tooltip);
    }

    /// A request as the GF client writes it: the fields after an optional send counter and
    /// checksum, both of which the server skips.
    #[cfg(test)]
    fn request<P: Packet>(stamped: bool, fields: &[&[u8]]) -> P {
        let mut bytes = vec![0, 0];
        bytes.extend(P::OPCODE.to_le_bytes());
        if stamped {
            bytes.extend([7, 0, 0, 0, 0xef, 0xbe, 0xad, 0xde]);
        }
        bytes.extend(fields.concat());
        patch(&mut bytes, 0).unwrap();
        assert_eq!(bytes.len(), P::MIN_SIZE, "opcode {}", P::OPCODE);
        P::decode(&bytes).unwrap()
    }

    #[test]
    fn gf_requests_carry_a_stamp_only_where_the_client_writes_one() {
        let id = 0x0102_0304_0506_0708_u64;
        let int = |value: i32| value.to_le_bytes();
        let place = [1.0_f32, -2.0, 3.0].map(f32::to_le_bytes).concat();

        let roll: C_REQUEST_DICE_THROW = request(true, &[&int(1), &int(5), &int(50)]);
        assert_eq!((roll.Channel, roll.MinRoll, roll.MaxRoll), (1, 5, 50));
        let teleport: C_TELEPORT_TO_POS = request(true, &[&int(3)]);
        assert_eq!(teleport.Index, 3);
        let sign: C_DESPAWN_BUILD_OBJECT = request(true, &[&id.to_le_bytes()]);
        assert_eq!(sign.GameId, id);
        let climb: C_BROADCAST_CLIMBING = request(true, &[&place]);
        assert_eq!([climb.X, climb.Y, climb.Z], [1.0, -2.0, 3.0]);
        let top: C_END_CLIMBING = request(true, &[&place, &90_i16.to_le_bytes()]);
        assert_eq!([top.X, top.Y, top.Z], [1.0, -2.0, 3.0]);
        assert_eq!(top.Heading, 90);
        request::<C_START_CLIMBING>(true, &[]);
        request::<C_UNMOUNT_VEHICLE>(true, &[]);
        let dialog: C_DIALOG = request(true, &[&int(1), &int(2), &int(3), &int(4)]);
        assert_eq!((dialog.Id, dialog.Index, dialog.QuestReward), (1, 2, 3));

        let bank: C_VIEW_WARE = request(false, &[&id.to_le_bytes(), &int(1), &int(72)]);
        assert_eq!((bank.GameId, bank.Type, bank.Offset), (id, 1, 72));
        let evolution: C_UNREGISTER_EVOLUTION_ITEM =
            request(false, &[&int(9), &id.to_le_bytes(), &int(88)]);
        assert_eq!(
            (evolution.ContractId, evolution.DbId, evolution.ItemId),
            (9, id, 88)
        );
        let raise: C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT =
            request(true, &[&int(9), &id.to_le_bytes(), &int(88), &int(3)]);
        assert_eq!(
            (raise.ContractId, raise.DbId, raise.ItemId, raise.Amount),
            (9, id, 88, 3)
        );
        let drop: C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT =
            request(false, &[&int(9), &id.to_le_bytes(), &int(88)]);
        assert_eq!((drop.ContractId, drop.DbId, drop.ItemId), (9, id, 88));
        let start: C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION = request(false, &[&int(9)]);
        assert_eq!(start.ContractId, 9);
        let commit: C_RQ_COMMIT_DECOMPOSITION_CONTRACT = request(false, &[&int(9)]);
        assert_eq!(commit.ContractId, 9);
    }

    #[test]
    fn gf_class_enhancement_list_layout() {
        let request = C_CLASS_ENHANCE_SKILL_LIST::default().encode().unwrap();
        assert_eq!(
            request,
            crate::frame(C_CLASS_ENHANCE_SKILL_LIST::OPCODE, &[]).unwrap()
        );
        let reply = |body: &[u8]| crate::frame(S_CLASS_ENHANCE_SKILL_LIST::OPCODE, body).unwrap();
        assert_eq!(
            S_CLASS_ENHANCE_SKILL_LIST::default().encode().unwrap(),
            reply(&[0; 4])
        );

        // Synthetic values distinguish the three words without assigning them meanings.
        let mut body = vec![2, 0, 8, 0, 8, 0, 24, 0];
        for value in [0x0102_0304_i32, -2, 3] {
            body.extend(value.to_le_bytes());
        }
        body.extend([24, 0, 0, 0]);
        for value in [4_i32, 5, 6] {
            body.extend(value.to_le_bytes());
        }
        let bytes = reply(&body);
        let list = S_CLASS_ENHANCE_SKILL_LIST::decode(&bytes).unwrap();
        let words: Vec<_> = list
            .Skills
            .iter()
            .map(|row| (row.Unk1, row.Unk2, row.Unk3))
            .collect();
        assert_eq!(words, [(0x0102_0304, -2, 3), (4, 5, 6)]);
        assert_eq!(list.encode().unwrap(), bytes);
        // The second row cannot link back to the first.
        body[22] = 8;
        assert!(S_CLASS_ENHANCE_SKILL_LIST::decode(&reply(&body)).is_err());
    }

    #[test]
    fn gf_dismantling_layouts() {
        let id = 0x0102_0304_0506_0708_u64;
        let words = |values: &[u16]| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        };
        let item = |here: u16, next: u16, item: i32, amount: i32| {
            [
                words(&[here, next]),
                id.to_le_bytes().to_vec(),
                item.to_le_bytes().to_vec(),
                amount.to_le_bytes().to_vec(),
            ]
            .concat()
        };
        // Two items in one request: count at 12, first item at 14, contract at 16.
        let mut add = words(&[60, C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT::OPCODE]);
        add.extend([7, 0, 0, 0, 0xef, 0xbe, 0xad, 0xde]);
        add.extend(words(&[2, 20]));
        add.extend(9_i32.to_le_bytes());
        add.extend(item(20, 40, 88, 3));
        add.extend(item(40, 0, 89, 1));
        let add = C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT::decode(&add).unwrap();
        assert_eq!(add.ContractId, 9);
        let items: Vec<_> = add
            .Items
            .iter()
            .map(|item| (item.DbId, item.ItemId, item.Amount))
            .collect();
        assert_eq!(items, [(id, 88, 3), (id, 89, 1)]);

        // Where the client reads the replies: arrays by the offset at 6, flags at 4 or 8.
        let added = S_RP_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
            Items: add.Items[..1].to_vec(),
        };
        let added = added.encode().unwrap();
        assert_eq!(added[6..8], [8, 0]);
        assert_eq!(added[8..], item(8, 0, 88, 3));
        let updated = S_RP_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT {
            Success: true,
            ContractId: 9,
            DbId: id,
            ItemId: 88,
            Amount: 3,
        };
        let updated = updated.encode().unwrap();
        assert_eq!((updated.len(), updated[4]), (25, 1));
        assert_eq!(updated[9..17], id.to_le_bytes());
        assert_eq!(updated[17..25], [88, 0, 0, 0, 3, 0, 0, 0]);
        let committed = S_RP_COMMIT_DECOMPOSITION_CONTRACT {
            Items: vec![DismantledItem { DbId: id }],
            Success: true,
            ContractId: 9,
        };
        let committed = committed.encode().unwrap();
        assert_eq!((&committed[6..8], committed[8]), (&[13, 0][..], 1));
        assert_eq!(committed[17..25], id.to_le_bytes());
    }

    #[test]
    fn enchant_and_repair_packets_have_the_sizes_and_places_the_client_uses() {
        assert_eq!(
            [
                C_REGISTER_ENCHANT_ITEM::MIN_SIZE,
                C_UNREGISTER_ENCHANT_ITEM::MIN_SIZE,
                C_START_ENCHANT::MIN_SIZE,
                C_REQUEST_ENCHANT::MIN_SIZE,
                C_REGISTER_REPAIR_ITEM::MIN_SIZE,
                C_UNREGISTER_REPAIR_ITEM::MIN_SIZE,
                C_START_REPAIR_ITEM::MIN_SIZE,
                C_REQUEST_REPAIR_ITEM::MIN_SIZE,
            ],
            [28, 20, 16, 20, 28, 20, 16, 28]
        );
        let shown = S_REGISTER_ENCHANT_ITEM {
            Materials: vec![EnchantMaterial::default(); 2],
            Chances: vec![EvolutionChance::default()],
            Additives: vec![EnchantAdditive::default()],
            BaseValues: vec![EnchantBaseValues::default()],
            ContractId: 0x11,
            CanEvolve: true,
            Damaged: true,
            Enchant: 0x12,
            EnchantMax: 0x13,
            ItemLevel: 1.0,
            Price: 0x14,
            HideChance: true,
            LevelLossChance: 0.25,
            DamageChance: 0.5,
            ..Default::default()
        }
        .encode()
        .unwrap();
        // The entries follow the 92 bytes of fields: 2 x 20, 12, 12 and 64.
        assert_eq!(shown.len(), 92 + 40 + 12 + 12 + 64);
        assert_eq!(
            [6, 10, 14, 18].map(|at| crate::field_u16(&shown, at).unwrap()),
            [92, 132, 144, 156]
        );
        assert_eq!(
            (shown[20], shown[36], shown[37], shown[38]),
            (0x11, 1, 1, 0)
        );
        assert_eq!([43, 63, 75, 83].map(|at| shown[at]), [0x12, 0x13, 0x14, 1]);
        for (at, value) in [(67, 1.0_f32), (84, 0.25), (88, 0.5)] {
            assert_eq!(shown[at..at + 4], value.to_le_bytes());
        }
        let result = S_RESULT_ENCHANT {
            Result: 3,
            Enchant: 9,
            ..Default::default()
        }
        .encode()
        .unwrap();
        assert_eq!((result.len(), result[8], result[24]), (28, 3, 9));
        let shown = S_REGISTER_REPAIR_ITEM {
            Enchant: 9,
            Price: 7,
            ..Default::default()
        }
        .encode()
        .unwrap();
        assert_eq!((shown.len(), shown[28], shown[29]), (49, 1, 9));
        assert_eq!(shown[41], 7);
        assert_eq!(S_UNREGISTER_REPAIR_ITEM::MIN_SIZE, 22);
        assert_eq!(S_RESULT_REPAIR_ITEM::MIN_SIZE, 21);
    }
}

pub fn frame(opcode: u16, payload: &[u8]) -> io::Result<Vec<u8>> {
    let len = u16::try_from(payload.len().saturating_add(4))
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "frame too long"))?;
    let mut result = Vec::with_capacity(len.into());
    result.extend(len.to_le_bytes());
    result.extend(opcode.to_le_bytes());
    result.extend(payload);
    Ok(result)
}

pub fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "invalid packet layout")
}

pub fn field_u16(bytes: &[u8], pos: usize) -> io::Result<u16> {
    let field = bytes
        .get(pos..)
        .and_then(|b| b.get(..2))
        .ok_or_else(invalid)?;
    Ok(u16::from_le_bytes(field.try_into().unwrap()))
}

pub fn account(bytes: &[u8]) -> io::Result<String> {
    let offset = usize::from(field_u16(bytes, 4)?);
    let ticket = usize::from(field_u16(bytes, 6)?);
    let length = usize::from(field_u16(bytes, 8)?);
    bytes.get(ticket..ticket + length).ok_or_else(invalid)?;
    let mut name = Vec::new();
    for pair in bytes.get(offset..).ok_or_else(invalid)?.as_chunks::<2>().0 {
        let word = u16::from_le_bytes(*pair);
        if word == 0 {
            return String::from_utf16(&name).map_err(|_| invalid());
        }
        name.push(word);
    }
    Err(invalid())
}

pub fn versions(bytes: &[u8]) -> io::Result<()> {
    let count = field_u16(bytes, 4)?;
    let mut next = usize::from(field_u16(bytes, 6)?);
    for _ in 0..count {
        if next < 8 || field_u16(bytes, next)? as usize != next {
            return Err(invalid());
        }
        bytes.get(next..next + 12).ok_or_else(invalid)?;
        let link = usize::from(field_u16(bytes, next + 2)?);
        if link != 0 && link < next + 12 {
            return Err(invalid());
        }
        next = link;
    }
    if next != 0 {
        return Err(invalid());
    }
    Ok(())
}
