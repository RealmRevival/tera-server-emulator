// SPDX-License-Identifier: AGPL-3.0-only
//! Settings that the client keeps on the server one by one: where its windows stand, the tabs of
//! the chat, and how buffs are shown. Only the client gives them a meaning. What is stored is the
//! answer to its question; one that cannot be read any more counts as none, so nothing in the
//! database can keep a player out. A setting that the server cannot read is not stored, and the
//! player stays connected.

use std::io;

use tera_database::{SettingsOwner, Store};
use tera_protocol::{opcode, packets::*, wire::Packet};

/// The largest setting that is stored, in bytes. More than a client with all its windows, tabs
/// and lists sends.
const LARGEST: usize = 32 * 1024;

/// The kinds in `account_client_options` and `character_client_options`.
const WINDOWS: u32 = 1;
const CHAT: u32 = 2;
const BUFFS: u32 = 10;
/// Parts of the settings for buffs.
const BUFF_PARTS: i32 = 3;

/// Whose settings a client asks for: those of its account, and of the character it plays or has
/// just left.
pub(crate) struct Owner {
    pub account: String,
    pub character: Option<i32>,
}

/// Whose setting one is.
pub(crate) enum SettingsTarget {
    Account(String),
    Character(i32),
}

impl SettingsTarget {
    pub(crate) fn owner(&self) -> SettingsOwner<'_> {
        match self {
            Self::Account(account) => SettingsOwner::Account(account),
            Self::Character(id) => SettingsOwner::Character(*id),
        }
    }
}

/// Makes the answer out of what is stored.
type Answer = Box<dyn FnOnce(Option<Vec<u8>>) -> io::Result<Vec<u8>> + Send>;

/// What a request wants from the store. It is read before the store is taken, since everybody
/// waits for that.
pub(crate) enum Task {
    Load {
        target: SettingsTarget,
        kind: u32,
        answer: Answer,
    },
    Save {
        target: SettingsTarget,
        kind: u32,
        data: Vec<u8>,
    },
}

impl Task {
    pub(crate) fn run(self, db: &Store) -> io::Result<Option<Vec<u8>>> {
        match self {
            Self::Load {
                target,
                kind,
                answer,
            } => {
                let stored = db.client_option(&target.owner(), kind);
                answer(stored.map_err(io::Error::other)?).map(Some)
            }
            Self::Save { target, kind, data } => db
                .save_client_option(&target.owner(), kind, &data)
                .map(|()| None)
                .map_err(io::Error::other),
        }
    }
}

/// What is to be done for a request, and what the client hears at once. Without a task there is
/// nothing to store or to look up.
pub(crate) fn read(
    owner: &Owner,
    code: u16,
    packet: &[u8],
) -> io::Result<(Option<Task>, Option<Vec<u8>>)> {
    let account = || SettingsTarget::Account(owner.account.clone());
    Ok(match code {
        opcode::C_REQUEST_CLIENT_UI_SETTING => {
            let answer = |stored| known::<S_REPLY_CLIENT_UI_SETTING>(stored).encode();
            (Some(load(account(), WINDOWS, answer)), None)
        }
        opcode::C_SAVE_CLIENT_UI_SETTING => {
            let request = C_SAVE_CLIENT_UI_SETTING::decode(packet).ok();
            let places = request.map(window_places);
            let task = places.and_then(|places| save(account(), WINDOWS, &places));
            (task, Some(S_SAVE_CLIENT_UI_SETTING::default().encode()?))
        }
        // Without tabs the client takes its own. It must not hear that something failed: it would
        // ask, or save, again at once and without end.
        opcode::C_REQUEST_CLIENT_CHAT_OPTION_SETTING => {
            let answer = |stored| {
                let reply = S_REPLY_CLIENT_CHAT_OPTION_SETTING {
                    Success: true,
                    ..known(stored)
                };
                reply.encode()
            };
            (Some(load(account(), CHAT, answer)), None)
        }
        opcode::C_SAVE_CLIENT_CHAT_OPTION_SETTING => {
            let request = C_SAVE_CLIENT_CHAT_OPTION_SETTING::decode(packet).ok();
            let task = request.and_then(|request| {
                let reply = S_REPLY_CLIENT_CHAT_OPTION_SETTING {
                    Tabs: request.Tabs,
                    Colors: request.Colors,
                    Success: true,
                };
                save(account(), CHAT, &reply)
            });
            let saved = S_SAVE_CLIENT_CHAT_OPTION_SETTING::default().encode()?;
            (task, Some(saved))
        }
        opcode::C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION => {
            let part = C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION::decode(packet)?.Part;
            let Some((target, kind)) = buffs(owner, part) else {
                return Ok((None, None));
            };
            let answer = move |stored| {
                let reply = S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION {
                    Part: part,
                    ..known(stored)
                };
                reply.encode()
            };
            (Some(load(target, kind, answer)), None)
        }
        opcode::C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION => {
            let request = C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION::decode(packet).ok();
            let task = request.and_then(|request| {
                let (target, kind) = buffs(owner, request.Part)?;
                let reply = S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION {
                    Data: request.Data,
                    Part: request.Part,
                    Compressed: request.Compressed,
                    Size: request.Size,
                };
                save(target, kind, &reply)
            });
            (task, None)
        }
        _ => (None, None),
    })
}

/// Whether the request stores something.
pub(crate) fn saves(code: u16) -> bool {
    matches!(
        code,
        opcode::C_SAVE_CLIENT_UI_SETTING
            | opcode::C_SAVE_CLIENT_CHAT_OPTION_SETTING
            | opcode::C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION
    )
}

/// The settings for buffs belong to a character, as most buffs do to a class.
fn buffs(owner: &Owner, part: i32) -> Option<(SettingsTarget, u32)> {
    let part = u32::try_from(part).ok().filter(|_| part < BUFF_PARTS)?;
    Some((SettingsTarget::Character(owner.character?), BUFFS + part))
}

fn window_places(request: C_SAVE_CLIENT_UI_SETTING) -> S_REPLY_CLIENT_UI_SETTING {
    let place = |window: SavedWindowEntry| WindowPlaceEntry {
        Name: window.Name,
        Moved: i32::from(window.Moved),
        X: window.X,
        Y: window.Y,
    };
    let on_screen = |window: &SavedWindowEntry| window.X.is_finite() && window.Y.is_finite();
    let windows = request.Windows.into_iter().filter(on_screen);
    S_REPLY_CLIENT_UI_SETTING {
        Windows: windows.map(place).collect(),
    }
}

fn load(
    target: SettingsTarget,
    kind: u32,
    answer: impl FnOnce(Option<Vec<u8>>) -> io::Result<Vec<u8>> + Send + 'static,
) -> Task {
    Task::Load {
        target,
        kind,
        answer: Box::new(answer),
    }
}

/// What is stored, or an answer without anything when that is nothing or cannot be read.
fn known<P: Packet + Default>(stored: Option<Vec<u8>>) -> P {
    stored
        .filter(|data| data.len() <= LARGEST)
        .and_then(|data| P::decode(&data).ok())
        .unwrap_or_default()
}

/// Stores the answer for the next time. One that is too large, also for a packet, leaves the last
/// one in place.
fn save(target: SettingsTarget, kind: u32, reply: &impl Packet) -> Option<Task> {
    let data = reply.encode().ok().filter(|data| data.len() <= LARGEST)?;
    Some(Task::Save { target, kind, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a request brings about, as the route does it.
    fn dispatch(db: &Store, owner: &Owner, code: u16, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let (task, reply) = read(owner, code, packet)?;
        let answer = task.map(|task| task.run(db)).transpose()?.flatten();
        Ok(answer.into_iter().chain(reply).collect())
    }

    fn wide(text: &str) -> Vec<u8> {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect()
    }

    /// A packet of the client: the fields behind the header, then `rest`.
    fn packet(code: u16, fields: &[u8]) -> Vec<u8> {
        let size = (4 + fields.len()) as u16;
        [&size.to_le_bytes(), &code.to_le_bytes(), fields].concat()
    }

    fn owner() -> Owner {
        Owner {
            account: "first".into(),
            character: Some(1),
        }
    }

    /// The bytes as the client lays them out: it leaves no gaps, and texts follow their entry.
    #[test]
    fn windows_and_tabs_of_the_client_are_read() {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let name = wide("Chat2");
        let entry = |at: u16, next: u16| {
            let mut bytes = [at, next, at + 15].map(u16::to_le_bytes).concat();
            bytes.push(1);
            bytes.extend([0.25_f32, 0.75].map(f32::to_le_bytes).concat());
            [bytes, name.clone()].concat()
        };
        let second = 16 + 15 + name.len() as u16;
        let mut save = [2_u16, 16].map(u16::to_le_bytes).concat();
        save.extend(7_u64.to_le_bytes());
        save.extend([entry(16, second), entry(second, 0)].concat());
        let save = packet(opcode::C_SAVE_CLIENT_UI_SETTING, &save);
        dispatch(&db, &owner(), opcode::C_SAVE_CLIENT_UI_SETTING, &save).unwrap();
        let ask = C_REQUEST_CLIENT_UI_SETTING { AccountId: 7 }
            .encode()
            .unwrap();
        let answer = dispatch(&db, &owner(), opcode::C_REQUEST_CLIENT_UI_SETTING, &ask).unwrap();
        let places = S_REPLY_CLIENT_UI_SETTING::decode(&answer[0]).unwrap();
        let place = WindowPlaceEntry {
            Name: "Chat2".into(),
            Moved: 1,
            X: 0.25,
            Y: 0.75,
        };
        assert_eq!(places.Windows, [place.clone(), place]);

        // One tab with two texts and two channels, and one colour.
        let (first, second) = (wide("Party"), wide(""));
        let texts = 20 + 33;
        let channels = texts + (first.len() + second.len()) as u16;
        let color = channels + 16;
        let mut save = [1_u16, 20, 1, color].map(u16::to_le_bytes).concat();
        save.extend(7_u64.to_le_bytes());
        let head = [20, 0, 2, channels, texts, texts + first.len() as u16, 3];
        save.extend(head.map(u16::to_le_bytes).concat());
        save.extend([1.0_f32, 2.0].map(f32::to_le_bytes).concat());
        save.extend([4_u16, 5, 6, 7].map(u16::to_le_bytes).concat());
        save.extend([1, 0, 1]);
        save.extend([first, second].concat());
        for (at, next, channel) in [(channels, channels + 8, 1_i32), (channels + 8, 0, 32)] {
            save.extend([at, next].map(u16::to_le_bytes).concat());
            save.extend(channel.to_le_bytes());
        }
        save.extend([color, 0].map(u16::to_le_bytes).concat());
        save.extend(32_i32.to_le_bytes());
        save.extend([10, 20, 30]);
        let save = packet(opcode::C_SAVE_CLIENT_CHAT_OPTION_SETTING, &save);
        let code = opcode::C_SAVE_CLIENT_CHAT_OPTION_SETTING;
        let saved = dispatch(&db, &owner(), code, &save).unwrap();
        assert!(
            S_SAVE_CLIENT_CHAT_OPTION_SETTING::decode(&saved[0])
                .unwrap()
                .Success
        );
        let ask = C_REQUEST_CLIENT_CHAT_OPTION_SETTING { AccountId: 7 }
            .encode()
            .unwrap();
        let code = opcode::C_REQUEST_CLIENT_CHAT_OPTION_SETTING;
        let answer = dispatch(&db, &owner(), code, &ask).unwrap();
        let chat = S_REPLY_CLIENT_CHAT_OPTION_SETTING::decode(&answer[0]).unwrap();
        let [tab] = chat.Tabs.as_slice() else {
            panic!("{:?}", chat.Tabs);
        };
        assert_eq!(
            (tab.Name.as_str(), tab.Padding.as_str(), tab.Id),
            ("Party", "", 3)
        );
        let channels: Vec<i32> = tab.Channels.iter().map(|entry| entry.Channel).collect();
        assert_eq!(channels, [1, 32]);
        assert_eq!(
            (tab.Unk2, tab.Unk6, tab.Unk7, tab.Unk8, tab.Unk9),
            (2.0, 7, true, false, true)
        );
        assert_eq!((chat.Colors[0].Channel, chat.Colors[0].Blue), (32, 30));
    }

    #[test]
    fn nothing_that_is_stored_or_sent_breaks_an_answer() {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let chat = opcode::C_REQUEST_CLIENT_CHAT_OPTION_SETTING;
        let ask = C_REQUEST_CLIENT_CHAT_OPTION_SETTING::default()
            .encode()
            .unwrap();
        let good = S_REPLY_CLIENT_CHAT_OPTION_SETTING {
            Success: false,
            ..Default::default()
        };
        let good = good.encode().unwrap();
        for stored in [
            vec![],
            vec![0xFF; 3],
            vec![0xFF; 5_000],
            vec![0; LARGEST + 1],
            good[..good.len() - 1].to_vec(),
            good.clone(),
        ] {
            let account = SettingsOwner::Account("first");
            db.save_client_option(&account, CHAT, &stored).unwrap();
            let answer = dispatch(&db, &owner(), chat, &ask).unwrap();
            let expected = S_REPLY_CLIENT_CHAT_OPTION_SETTING::default();
            assert_eq!(answer, [expected.encode().unwrap()]);
        }
        // A save that cannot be read, or is too large, leaves the last one.
        let save = |windows: usize, name: &str| C_SAVE_CLIENT_UI_SETTING {
            Windows: vec![
                SavedWindowEntry {
                    Name: name.into(),
                    ..Default::default()
                };
                windows
            ],
            AccountId: 0,
        };
        let code = opcode::C_SAVE_CLIENT_UI_SETTING;
        let small = save(1, "Chat2").encode().unwrap();
        dispatch(&db, &owner(), code, &small).unwrap();
        let large = save(1_000, "InventoryWindow").encode().unwrap();
        // Smaller than a packet, and larger than one as an answer.
        let nameless = save(3_700, "").encode().unwrap();
        for bad in [
            large,
            nameless,
            small[..small.len() - 3].to_vec(),
            packet(code, &[9; 8]),
        ] {
            assert_eq!(dispatch(&db, &owner(), code, &bad).unwrap().len(), 1);
            let account = SettingsOwner::Account("first");
            let stored = db.client_option(&account, WINDOWS).unwrap();
            let known: S_REPLY_CLIENT_UI_SETTING = known(stored);
            assert_eq!(known.Windows.len(), 1);
        }
    }

    #[test]
    fn settings_for_buffs_belong_to_the_character_and_have_three_parts() {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let save = |part: i32| {
            let request = C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION {
                Data: vec![1, 2, part as u8],
                Part: part,
                Compressed: true,
                Size: 40,
            };
            request.encode().unwrap()
        };
        let ask = |owner: &Owner, part: i32| {
            let ask = C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION { Part: part };
            let code = opcode::C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION;
            let answer = dispatch(&db, owner, code, &ask.encode().unwrap()).unwrap();
            answer.first().map(|answer| {
                S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION::decode(answer).unwrap()
            })
        };
        let other = Owner {
            character: Some(2),
            ..owner()
        };
        let nobody = Owner {
            character: None,
            ..owner()
        };
        for id in [1, 2] {
            let user = C_CREATE_USER {
                Name: format!("Name{id}"),
                ..Default::default()
            };
            assert!(db.create("first", &user).unwrap());
        }
        for part in [-1, 0, 2, 3, i32::MAX] {
            let code = opcode::C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION;
            for owner in [&owner(), &nobody] {
                assert!(dispatch(&db, owner, code, &save(part)).unwrap().is_empty());
            }
        }
        let known = ask(&owner(), 2).unwrap();
        assert_eq!((known.Data, known.Part, known.Size), (vec![1, 2, 2], 2, 40));
        // A part without anything is answered too: the client saves nothing before that.
        for (owner, part) in [(owner(), 1), (other, 0)] {
            let known = ask(&owner, part).unwrap();
            assert_eq!((known.Data.len(), known.Part), (0, part));
        }
        assert!(ask(&owner(), 3).is_none() && ask(&nobody, 0).is_none());
        // One that was deleted meanwhile.
        let gone = Owner {
            character: Some(99),
            ..owner()
        };
        let code = opcode::C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION;
        dispatch(&db, &gone, code, &save(0)).unwrap();
        assert!(ask(&gone, 0).unwrap().Data.is_empty());
    }
}
