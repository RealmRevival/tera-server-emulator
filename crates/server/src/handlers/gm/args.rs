// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

enum Value {
    Int(i64),
    Text(String),
}

/// Arguments checked against the catalogued parameters. Missing optional values without a
/// default are `None`.
pub(super) struct Args(Vec<Option<Value>>);

impl Args {
    pub(super) fn parse(command: &catalog::Command, rest: &str) -> Result<Self, String> {
        let mut words = rest.split_whitespace().peekable();
        let mut values = Vec::with_capacity(command.params.len());
        let last = command.params.len().saturating_sub(1);
        for (index, param) in command.params.iter().enumerate() {
            let word = if param.kind == ParamKind::Text && index == last {
                let text: Vec<&str> = words.by_ref().collect();
                (!text.is_empty()).then(|| text.join(" "))
            } else {
                words.next().map(str::to_owned)
            };
            let word = match word {
                Some(word) => Some(word),
                None if param.optional => (!param.default.is_empty()).then(|| param.default.into()),
                None => return Err(format!("Usage: {}", command.usage())),
            };
            values.push(match (word, &param.kind) {
                (None, _) => None,
                (Some(word), ParamKind::Integer { min, max }) => {
                    // Coordinates are often copied with their decimals.
                    let whole = word.split_once('.').map_or(&word[..], |(whole, part)| {
                        let decimals = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
                        if decimals { whole } else { &word }
                    });
                    let value: i64 = whole
                        .parse()
                        .map_err(|_| format!("{} must be a whole number.", param.name))?;
                    if !(*min..=*max).contains(&value) {
                        return Err(format!("{} must be between {min} and {max}.", param.name));
                    }
                    Some(Value::Int(value))
                }
                (Some(word), ParamKind::Text) => Some(Value::Text(word)),
            });
        }
        if words.peek().is_some() {
            return Err(format!("Usage: {}", command.usage()));
        }
        Ok(Self(values))
    }

    pub(super) fn int(&self, index: usize) -> Option<i64> {
        match self.0.get(index)? {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn text(&self, index: usize) -> &str {
        match self.0.get(index) {
            Some(Some(Value::Text(text))) => text,
            _ => "",
        }
    }
}
/// `on`, `off`, `1`, `0`, or nothing to toggle `current`.
pub(super) fn switch(args: &Args, current: bool) -> Result<bool, String> {
    match args.text(0).to_ascii_lowercase().as_str() {
        "" => Ok(!current),
        "on" | "1" => Ok(true),
        "off" | "0" => Ok(false),
        other => Err(format!("Expected on or off, not `{other}`.")),
    }
}

pub(super) fn int(args: &Args, index: usize) -> i64 {
    args.int(index).unwrap_or_default()
}
