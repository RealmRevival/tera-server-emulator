// SPDX-License-Identifier: AGPL-3.0-only
//! What players take in the air and the ways it flies, from `NpcInteractionData` and
//! `FlyObjectData`.

use std::io;

use crate::{Document, FlightMove, FlightNeed, NpcFlight, NpcInteraction, Value};

use super::{Attributes, fields, sheets};

fn vector(row: &Attributes, name: &str) -> io::Result<[f32; 3]> {
    let Some(Value::Text(text)) = row.value(name) else {
        return Ok([0.0; 3]);
    };
    let numbers: Result<Vec<f32>, _> = text.split(',').map(|part| part.trim().parse()).collect();
    let numbers = numbers.ok().and_then(|numbers| numbers.try_into().ok());
    numbers.ok_or_else(|| {
        let problem = format!("FlyMove@{name}: {text:?} is no direction");
        io::Error::new(io::ErrorKind::InvalidData, problem)
    })
}

pub(crate) fn npc_interactions(doc: &Document) -> io::Result<Vec<NpcInteraction>> {
    let mut rules = Vec::new();
    super::rows(doc, "NpcInteractionData", |row| {
        let needs = row.integer("checkAbnormality", 0);
        rules.push(NpcInteraction {
            id: row.integer("id", 0) as u32,
            points: row.precise("point") as i64,
            distance: row.precise("distance") as f32,
            interval_ms: row.integer("interval", 0).max(0) as u32,
            needs: u32::try_from(needs).ok().filter(|&id| id != 0),
            in_mission: row.flag("inFieldEvent"),
            flight: match row.value("interactOnFly") {
                Some(Value::Text(text)) if &**text == "onFly" => FlightNeed::Flying,
                Some(Value::Text(text)) if &**text == "onFlyMove" => FlightNeed::Moving,
                _ => FlightNeed::None,
            },
        });
    })?;
    rules.sort_by_key(|rule| rule.id);
    Ok(rules)
}

pub(crate) fn npc_flights(doc: &Document) -> io::Result<Vec<NpcFlight>> {
    let mut flights = Vec::new();
    for sheet in sheets(doc, "FlyObjectData")? {
        for sequence in doc.children(sheet)? {
            let own = fields(doc, Some(sequence))?;
            let mut moves = Vec::new();
            for step in doc.children(sequence)? {
                let step = fields(doc, Some(step))?;
                moves.push(FlightMove {
                    accel: vector(&step, "accel")?,
                    limit: vector(&step, "speedLimit")?,
                    seconds: step.precise("moveInterval") as f32,
                });
            }
            flights.push(NpcFlight {
                id: own.integer("id", 0) as u32,
                repeats: own.flag("loop"),
                moves,
            });
        }
    }
    flights.sort_by_key(|flight| flight.id);
    Ok(flights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Value::{Bool, Integer, Text},
        runtime_extraction::vanguard::tests::{Row, document},
    };

    #[test]
    fn rules_and_ways_of_what_is_in_the_air() {
        let rule = |id, need: &str, check| {
            let attrs = vec![
                ("id", Integer(id)),
                ("point", Text("1250".into())),
                ("distance", Integer(100)),
                ("interval", Integer(10_000)),
                ("inFieldEvent", Bool(true)),
                ("interactOnFly", Text(need.into())),
                ("checkAbnormality", Integer(check)),
            ];
            Row("InteractionRule", attrs, vec![])
        };
        let step = |accel: &str| {
            let attrs = vec![
                ("accel", Text(accel.into())),
                ("speedLimit", Text("0.0,-60.5,1.0".into())),
                ("moveInterval", Integer(2)),
            ];
            Row("FlyMove", attrs, vec![])
        };
        let way = Row(
            "FlyMoveSequence",
            vec![("id", Integer(8)), ("loop", Bool(true))],
            vec![step("1.0,0.0,0.0"), step("0.0,0.0,0.0")],
        );
        let rules = vec![rule(200, "onFly", 630_510), rule(100, "onFlyMove", 0)];
        let doc = document(Row(
            "",
            vec![],
            vec![
                Row("NpcInteractionData", vec![], rules),
                Row("FlyObjectData", vec![], vec![way]),
            ],
        ));
        let rules = npc_interactions(&doc).unwrap();
        assert_eq!((rules[0].id, rules[0].points), (100, 1_250));
        assert_eq!(rules[0].flight, FlightNeed::Moving);
        assert_eq!((rules[0].needs, rules[1].needs), (None, Some(630_510)));
        assert_eq!(rules[1].flight, FlightNeed::Flying);
        assert!(rules[1].in_mission);
        let flights = npc_flights(&doc).unwrap();
        assert!(flights[0].repeats && flights[0].id == 8);
        assert_eq!(flights[0].moves[0].accel, [1.0, 0.0, 0.0]);
        assert_eq!(flights[0].moves[1].limit, [0.0, -60.5, 1.0]);
        assert_eq!(flights[0].seconds(), 4.0);
    }
}
