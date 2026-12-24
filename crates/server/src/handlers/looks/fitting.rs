// SPDX-License-Identifier: AGPL-3.0-only
//! Fitting accessories (contract 91): the player moves, turns and scales what it wears in the
//! costume slots of head, face and back. The client opens the window from its menu. GF asked for
//! an item that its data does not name, so it costs nothing here, which the client can show.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_assets::constant;
use tera_database::{Container, Fitting};
use tera_protocol::{packets::*, wire::Packet};

use super::*;
use crate::{
    handlers::enchanting, persistence::with_database, social::system_message, world::Visit,
};

pub(crate) const CONTRACT: i32 = 91;
static NEXT_ID: AtomicI32 = AtomicI32::new(100_000);
/// Head, face and back among the costumes.
const SLOTS: [u32; 3] = [14, 15, 18];

/// Opens and closes the window; `None` for other contracts.
pub(crate) fn contract(
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT if C_REQUEST_CONTRACT::decode(packet)?.Type == CONTRACT => {
            if !enchanting::may_open(visit) {
                return system_message("SMT_ACCESSORY_TRANSFORMER_CLOSED", &[]).map(Some);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.fitting = Some(id);
            enchanting::opened(visit, CONTRACT, id).map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            let open = visit.contracts.fitting.take_if(|open| *open == request.Id);
            let ended = open.map(|id| enchanting::cancelled(visit, CONTRACT, id));
            ended.transpose().map(|frame| Some(Vec::from_iter(frame)))
        }
        _ => Ok(None),
    }
}

/// The price of saving: none.
pub(super) fn price(visit: &Visit, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let request = C_REQUEST_ACCESSORY_COST_INFO::decode(packet)?;
    if visit.contracts.fitting != Some(request.ContractId) {
        return Ok(Vec::new());
    }
    Ok(vec![S_RESPONSE_ACCESSORY_COST_INFO::default().encode()?])
}

/// The sliders of the client reach no farther. A forged number would hide a player or the view.
fn is_possible(fit: &StyleTransform) -> bool {
    let within = |value: f32, most: f64| value.is_finite() && f64::from(value.abs()) <= most + 0.01;
    let scale = f64::from(fit.Scale);
    let scales = constant("fitting_least_scale")..=constant("fitting_most_scale") + 0.01;
    fit.Scale.is_finite()
        && scales.contains(&(scale + 0.005))
        && [fit.TransX, fit.TransY, fit.TransZ]
            .into_iter()
            .all(|value| within(value, constant("fitting_most_shift")))
        && [fit.RotX, fit.RotY, fit.RotZ]
            .into_iter()
            .all(|value| within(value, constant("fitting_most_turn")))
}

pub(super) async fn save(
    ctx: &ServerContext,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let request = C_COMMIT_ACCESSORY_TRANSFORM::decode(packet)?;
    if visit.contracts.fitting != Some(request.ContractId) {
        return Ok(Vec::new());
    }
    let answer = |success| S_COMMIT_ACCESSORY_TRANSFORM_RESULT { Success: success }.encode();
    // The last three have no sliders.
    let fit = StyleTransform {
        DebugX: 0.0,
        DebugY: 0.0,
        DebugZ: 0.0,
        ..request.Fit
    };
    if !is_possible(&fit) {
        return Ok(vec![answer(false)?]);
    }
    let (owner, id) = (visit.character().Id, request.DbId as i64);
    let numbers = numbers(&fit);
    let fitted = with_database(ctx.db.clone(), move |store| {
        let item = store.item(owner, id).map_err(io::Error::other)?;
        let worn = item.filter(|item| {
            item.position.container == Container::Equipment && SLOTS.contains(&item.position.slot)
        });
        let Some(item) = worn else {
            return Ok(None);
        };
        store
            .fit_accessory(owner, id, numbers)
            .map_err(io::Error::other)?;
        Ok(Some((item.position.slot, item.template)))
    });
    let Some((slot, item)) = fitted.await? else {
        return Ok(vec![answer(false)?]);
    };
    let shown = visit.fit(slot, item, fit)?;
    visit.tell_viewers(&shown);
    Ok(vec![answer(true)?, shown])
}

fn numbers(fit: &StyleTransform) -> Fitting {
    let numbers = [
        fit.Scale, fit.RotX, fit.RotY, fit.RotZ, fit.TransX, fit.TransY, fit.TransZ,
    ];
    Fitting(numbers.map(f32::to_bits))
}

/// How a piece sits; as it was made without a fitting.
pub(crate) fn transform(fitting: Option<Fitting>) -> StyleTransform {
    let Some(Fitting(numbers)) = fitting else {
        return StyleTransform::default();
    };
    let [scale, rot_x, rot_y, rot_z, x, y, z] = numbers.map(f32::from_bits);
    StyleTransform {
        Scale: scale,
        RotX: rot_x,
        RotY: rot_y,
        RotZ: rot_z,
        TransX: x,
        TransY: y,
        TransZ: z,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fittings_stay_within_the_sliders() {
        let fit = |scale, shift, turn| StyleTransform {
            Scale: scale,
            TransY: shift,
            RotZ: turn,
            ..Default::default()
        };
        assert!(is_possible(&StyleTransform::default()));
        assert!(is_possible(&fit(0.3, -2.6, 20_000.0)));
        assert!(is_possible(&fit(1.1, 2.6, -20_000.0)));
        for forged in [
            fit(0.2, 0.0, 0.0),
            fit(50.0, 0.0, 0.0),
            fit(1.0, 3.0, 0.0),
            fit(1.0, 0.0, 30_000.0),
            fit(f32::NAN, 0.0, 0.0),
            fit(1.0, f32::INFINITY, 0.0),
        ] {
            assert!(!is_possible(&forged), "{forged:?}");
        }
        let saved = fit(0.5, 1.3, 7_000.0);
        assert_eq!(transform(Some(numbers(&saved))).TransY, 1.3);
    }
}
