// SPDX-License-Identifier: AGPL-3.0-only
//! The client's picture format, as far as a guild emblem needs it. The client turns a bitmap of
//! 64 by 64 pixels into it before the upload, and every other client decodes what the server
//! passes on. So nothing is passed on that the client could not have written: every length has to
//! add up, and every pixel needs a colour.

use super::*;

/// Pixels on each side of an emblem.
const SIDE: u32 = 64;
const PIXELS: usize = (SIDE * SIDE) as usize;
/// `flags`: three bits of transparency for each pixel follow the picture.
const TRANSPARENT: u32 = 1;
/// `flags`: the pixels are 256 shades of grey, and there is no palette.
const GREY: u32 = 2;
/// The largest emblem: 256 colours and transparency.
const MOST_BYTES: usize = 16 + 4 + 3 * 256 + 4 + PIXELS + 4 + 3 * PIXELS / 8;

/// The leader uploads an emblem, or takes the present one away with an empty upload.
pub(super) async fn upload(ctx: &ServerContext, player: i32, data: Vec<u8>) -> io::Result<Frames> {
    let refused = || system_message("SMT_GUILDSETTING_FAIL_MSG", &[]);
    if data.is_empty() {
        return in_hall(ctx, move |hall| {
            let removed = hall.store.remove_own_guild_emblem(player);
            match removed.map_err(io::Error::other)? {
                // Nobody has to hear of an emblem that was not there.
                Ok(None) => Ok(Vec::new()),
                Ok(Some(guild)) => hall.new_emblem(guild),
                Err(_) => refused(),
            }
        })
        .await;
    }
    // Everybody else waits for the store, so the picture is looked at before.
    if !is_emblem(&data) {
        return system_message("SMT_GUILD_SYMBOL_CANT_REG_IMAGE", &[]);
    }
    if !ctx.guild_emblems {
        return refused();
    }
    in_hall(ctx, move |hall| {
        let now = hall.now();
        let set = hall.store.set_guild_emblem(player, &data, now);
        match set.map_err(io::Error::other)? {
            Ok(guild) => hall.new_emblem(guild),
            Err(_) => refused(),
        }
    })
    .await
}

/// A picture goes only to who asks for it. Without an answer the client shows none and asks for
/// its next one. Who asks faster than any client gets nothing either.
pub(super) async fn picture(ctx: &ServerContext, player: i32, name: String) -> io::Result<Frames> {
    if !ctx.players.lock().guilds.take_picture(player) {
        return Ok(Vec::new());
    }
    let wanted = name.clone();
    let picture = with_database(ctx.db.clone(), move |store| {
        store.guild_emblem(&wanted).map_err(io::Error::other)
    })
    .await?;
    let frame = |data| {
        S_IMAGE_DATA {
            Name: name,
            Data: data,
        }
        .encode()
    };
    picture.map(frame).into_iter().collect()
}

impl Hall<'_> {
    fn new_emblem(&self, guild: i32) -> io::Result<Frames> {
        self.show_emblem(guild)?;
        system_message("SMT_GUILDSETTING_SUCCESS_MSG", &[])
    }

    /// Shows the present emblem of `guild` to its members and to those who see one of them.
    fn show_emblem(&self, guild: i32) -> io::Result<()> {
        let Some(guild) = self.guild(guild)? else {
            return Ok(());
        };
        let members = self.players.lock().guilds.online_members(guild.id);
        for member in members {
            self.show_name(member)?;
        }
        self.show_guild(&guild)
    }
}

/// Takes the emblem of the guild called `name` away, for a GM. `None` without such a guild,
/// `false` when it had no emblem.
pub async fn remove_emblem(ctx: &ServerContext, name: &str) -> io::Result<Option<bool>> {
    let name = name.to_owned();
    in_hall(ctx, move |hall| {
        let guild = hall.store.guild_named(&name).map_err(io::Error::other)?;
        let Some(guild) = guild else {
            return Ok(None);
        };
        let removed = hall.store.remove_guild_emblem(guild);
        let removed = removed.map_err(io::Error::other)?;
        if removed {
            hall.show_emblem(guild)?;
        }
        Ok(Some(removed))
    })
    .await
}

/// Whether `data` is an emblem the client can have written.
fn is_emblem(data: &[u8]) -> bool {
    data.len() <= MOST_BYTES && whole(data).is_some_and(|rest| rest.is_empty())
}

/// Reads one emblem and returns what follows it.
fn whole(data: &[u8]) -> Option<&[u8]> {
    let data = data.strip_prefix(b"TERA")?;
    let (version, data) = number(data)?;
    let (width, data) = number(data)?;
    let (flags, data) = number(data)?;
    if version > 1 || width != SIDE || flags & !(TRANSPARENT | GREY) != 0 {
        return None;
    }
    let (colours, data) = if flags & GREY == 0 {
        let (colours, data) = number(data)?;
        let colours = usize::try_from(colours).ok()?;
        if !(1..=256).contains(&colours) {
            return None;
        }
        (colours, data.get(3 * colours..)?)
    } else {
        (256, data)
    };
    let (pixels, data) = number(data)?;
    if pixels as usize != PIXELS {
        return None;
    }
    let (picture, data) = data.split_at_checked(PIXELS)?;
    if picture.iter().any(|&colour| usize::from(colour) >= colours) {
        return None;
    }
    if flags & TRANSPARENT == 0 {
        return Some(data);
    }
    let (bits, data) = number(data)?;
    (bits as usize == 3 * PIXELS).then(|| data.get(3 * PIXELS / 8..))?
}

fn number(data: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = data.split_first_chunk()?;
    Some((u32::from_le_bytes(*number), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emblem(flags: u32, colours: u32, pixel: u8) -> Vec<u8> {
        let mut data = b"TERA".to_vec();
        let mut put = |number: u32| data.extend(number.to_le_bytes());
        put(1);
        put(SIDE);
        put(flags);
        if flags & GREY == 0 {
            data.extend(colours.to_le_bytes());
            data.resize(data.len() + 3 * colours as usize, 7);
        }
        data.extend((PIXELS as u32).to_le_bytes());
        data.resize(data.len() + PIXELS, pixel);
        if flags & TRANSPARENT != 0 {
            data.extend((3 * PIXELS as u32).to_le_bytes());
            data.resize(data.len() + 3 * PIXELS / 8, 0xFF);
        }
        data
    }

    #[test]
    fn an_upload_that_names_more_than_it_brings_is_no_packet() {
        let whole = C_UPDATE_GUILD_LOGO {
            Data: emblem(GREY, 0, 1),
        };
        let whole = whole.encode().unwrap();
        assert!(C_UPDATE_GUILD_LOGO::decode(&whole).is_ok());
        for length in [6, 8, 100, whole.len() - 1] {
            let mut half = whole[..length].to_vec();
            half[..2].copy_from_slice(&(length as u16).to_le_bytes());
            assert!(C_UPDATE_GUILD_LOGO::decode(&half).is_err(), "{length}");
        }
        // The client takes an emblem away with these four bytes.
        let none = [8, 0, 0xfa, 0x8f, 8, 0, 0, 0];
        let none = C_UPDATE_GUILD_LOGO::decode(&none).unwrap();
        assert!(none.Data.is_empty());
    }

    #[test]
    fn only_whole_emblems_of_64_by_64_pixels_pass() {
        assert_eq!(emblem(TRANSPARENT, 256, 255).len(), MOST_BYTES);
        for good in [
            emblem(0, 1, 0),
            emblem(TRANSPARENT, 256, 255),
            emblem(GREY, 0, 255),
            emblem(GREY | TRANSPARENT, 0, 9),
        ] {
            assert!(is_emblem(&good));
            // Neither a byte less nor one more.
            for length in 0..good.len() {
                assert!(!is_emblem(&good[..length]), "{length}");
            }
            assert!(!is_emblem(&[&good[..], &[0]].concat()));
        }
        // A pixel without a colour, no colours, too many, an unknown flag.
        assert!(!is_emblem(&emblem(0, 5, 5)));
        assert!(!is_emblem(&emblem(0, 0, 0)));
        assert!(!is_emblem(&emblem(0, 257, 0)));
        assert!(!is_emblem(&emblem(4, 1, 0)));
        // Magic, version, width and the number of pixels.
        for (at, value) in [(0, b'X'), (4, 2), (8, 32), (8, 128), (9, 1), (24, 1)] {
            let mut bad = emblem(0, 1, 0);
            bad[at] = value;
            assert!(!is_emblem(&bad), "{at}");
        }
    }
}
