// SPDX-License-Identifier: AGPL-3.0-only
//! The TERA server switches and GM commands shown by the launcher.

use emu_launcher_core::{
    gm::{Delivery, GmCommand, GmParam},
    options::{OptionCategory, OptionSpec},
};
use tera_assets::gm::ParamKind;

pub const RUNTIME_CATALOG_ENV: &str = "TERA_GAME_DATA_PATH";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Schema {
    categories: Vec<Category>,
    toggles: Vec<Switch<bool>>,
    texts: Vec<Switch<String>>,
}

#[derive(serde::Deserialize)]
struct Category {
    id: String,
    title: String,
}

#[derive(serde::Deserialize)]
struct Switch<T> {
    key: String,
    section: String,
    category: String,
    label: String,
    description: String,
    #[serde(rename = "default", alias = "placeholder")]
    value: T,
}

fn schema() -> &'static Schema {
    static DATA: std::sync::OnceLock<Schema> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("../../../assets/launcher/options.json"))
            .expect("embedded launcher options")
    })
}

pub fn option_categories() -> Vec<OptionCategory> {
    schema()
        .categories
        .iter()
        .map(|c| OptionCategory {
            id: c.id.clone(),
            title: c.title.clone(),
        })
        .collect()
}

pub fn server_options() -> Vec<OptionSpec> {
    let options = schema();
    options
        .texts
        .iter()
        .map(|t| {
            assert_eq!(t.section, "server");
            OptionSpec::text(&t.key, &t.category, &t.label, &t.description, &t.value)
        })
        .chain(options.toggles.iter().map(|t| {
            assert_eq!(t.section, "server");
            OptionSpec::toggle(&t.key, &t.category, &t.label, &t.description, t.value)
        }))
        .collect()
}

/// Commands the server implements, grouped by catalog category. Every one runs through the
/// server GM bridge inside the target character's session, so the launcher sends them all.
pub fn gm_commands() -> Vec<GmCommand> {
    tera_assets::gm::implemented()
        .map(|command| {
            command.params.iter().fold(
                GmCommand::new(
                    &format!("/@{}", command.name),
                    tera_assets::gm::category_title(command.category),
                    command.summary,
                    Delivery::Remote,
                ),
                |entry, param| {
                    let spec = match param.kind {
                        ParamKind::Integer { min, max } => GmParam::integer(
                            param.name,
                            &format!("{min} to {max}."),
                            min,
                            max,
                            param.default,
                        ),
                        ParamKind::Text => GmParam::text(param.name, "Free text.", param.default),
                    };
                    entry.param(if param.optional {
                        spec.optional()
                    } else {
                        spec
                    })
                },
            )
        })
        .collect()
}

/// The kind of ID (`tera_datacenter::catalog::GmName`) a GM parameter takes.
fn id_kind(param: &str) -> Option<&'static str> {
    Some(match param {
        "npc" => "npc",
        "item" | "item_id" | "first" | "last" => "item",
        "quest" | "quest_id" => "quest",
        "skill_id" => "skill",
        "abnormality_id" => "abnormality",
        "crest" => "crest",
        "passivity" => "passivity",
        "social" => "social",
        "achievement" => "achievement",
        _ => return None,
    })
}

/// A pick list for one parameter of one command.
pub struct IdChoices {
    pub command: String,
    pub param: String,
    /// `ID — name: description [group]`; the console searches and filters these.
    pub choices: Vec<String>,
}

/// Pick lists for every parameter that takes an ID the catalog names.
pub fn id_choices(names: Vec<tera_datacenter::catalog::GmName>) -> Vec<IdChoices> {
    let mut lists = std::collections::HashMap::<String, Vec<String>>::new();
    for name in names {
        lists
            .entry(name.kind)
            .or_default()
            .push(format!("{} \u{2014} {}", name.id, name.text));
    }
    let commands = gm_commands();
    let mut output = Vec::new();
    for command in &commands {
        for param in &command.params {
            if let Some(choices) = id_kind(&param.name).and_then(|kind| lists.get(kind)) {
                output.push(IdChoices {
                    command: command.name.clone(),
                    param: param.name.clone(),
                    choices: choices.clone(),
                });
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn id_parameters_get_named_choices() {
        let name = |kind: &str, id: &str, text: &str| tera_datacenter::catalog::GmName {
            kind: kind.into(),
            id: id.into(),
            text: text.into(),
        };
        let lists = id_choices(vec![
            name("npc", "827:5017", "Agitated Ghilliedhu: Lv 1 [Monster]"),
            name("item", "6552", "Prime Recovery Potable [combat]"),
        ]);
        let list = |command: &str| lists.iter().find(|list| list.command == command);
        let npcs = list("/@spawnnpc").unwrap();
        assert_eq!(npcs.param, "npc");
        let mut command = gm_commands()
            .into_iter()
            .find(|command| command.name == "/@spawnnpc")
            .unwrap();
        command.params[0].kind = emu_launcher_core::gm::ParamKind::Choice(npcs.choices.clone());
        assert!(command.params[0].validate("827:5017").is_ok());
        assert!(command.params[0].validate("827:1").is_err());
        assert_eq!(list("/@item_add").unwrap().choices.len(), 1);
        // Kinds the catalog does not name keep their plain field.
        assert!(list("/@start_quest").is_none());
    }

    #[test]
    fn catalog_is_consistent() {
        let categories: HashSet<_> = option_categories().into_iter().map(|c| c.id).collect();
        let options = server_options();
        let keys: HashSet<_> = options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(keys.len(), options.len());
        assert_eq!(categories.len(), schema().categories.len());
        assert!(keys.contains(RUNTIME_CATALOG_ENV));
        assert!(options.iter().all(|o| categories.contains(&o.category)));
        assert!(options.iter().all(|o| o.key.starts_with("TERA_")));
        let names: HashSet<_> = gm_commands().into_iter().map(|c| c.name).collect();
        assert_eq!(names.len(), gm_commands().len());
        let item = gm_commands()
            .into_iter()
            .find(|command| command.name == "/@item_add")
            .unwrap();
        assert_eq!(item.compose(&[]), "/@item_add 6552");
        assert_eq!(item.category, "Items & inventory");
    }
}
