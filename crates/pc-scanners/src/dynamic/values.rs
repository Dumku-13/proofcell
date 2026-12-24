//! Other values for an ordinary request that was refused. Only values Proofcell made up are
//! ever replaced, never one the user gave, and nothing is tried where that would be guessing
//! a password.

use super::request::{Input, guess};
use pc_core::{ParamLocation, ProjectConfig, Sample};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What to send instead of a made-up value, by `Input::key`.
pub(crate) type Values = BTreeMap<String, Value>;

const MAX_VARIANTS: usize = 8;

/// The words of a name: `returnTo`, `return_to` and `return-to` are `return` and `to`.
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && after_lower) {
            words.push(String::new());
        }
        if c.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(c.to_lowercase());
        }
        after_lower = c.is_lowercase() || c.is_numeric();
    }
    words.retain(|word| !word.is_empty());
    words
}

fn has_word(name: &str, any_of: &[&str]) -> bool {
    words(name).iter().any(|w| any_of.contains(&w.as_str()))
}

/// Whether the endpoint asks for a password or the like.
pub(crate) fn asks_for_a_secret(inputs: &[Input]) -> bool {
    inputs.iter().any(|input| {
        let joined = words(&input.name).concat();
        ["password", "passwd", "passcode", "passphrase", "pwd"]
            .iter()
            .any(|w| joined.contains(w))
            || has_word(
                &input.name,
                &["pass", "pin", "otp", "totp", "mfa", "secret"],
            )
    })
}

/// Inputs that carry proof of who someone is: a value for these is never guessed at.
fn is_credential(name: &str) -> bool {
    words(name).concat().contains("token")
        || has_word(
            name,
            &[
                "key",
                "apikey",
                "code",
                "sig",
                "signature",
                "session",
                "sid",
                "auth",
                "jwt",
            ],
        )
}

/// What the user gave for an input of the same name on any endpoint.
fn given_elsewhere(config: &ProjectConfig, name: &str) -> Vec<Value> {
    config
        .samples
        .values()
        .filter_map(|sample| {
            let text = sample.params.get(name).or_else(|| sample.query.get(name));
            let field = sample.body.as_ref().and_then(|body| body.get(name));
            text.map(|t| json!(t))
                .or_else(|| field.filter(|v| v.is_string() || v.is_number()).cloned())
        })
        .take(2)
        .collect()
}

/// Values worth trying for one input, the likeliest first.
fn others(config: &ProjectConfig, input: &Input) -> Vec<Value> {
    let typed = input.location == ParamLocation::Body;
    let number = |n: u32| {
        if typed {
            json!(n)
        } else {
            json!(n.to_string())
        }
    };
    let mut values = given_elsewhere(config, &input.name);
    let leads_somewhere = has_word(
        &input.name,
        &[
            "to",
            "next",
            "url",
            "uri",
            "link",
            "redirect",
            "return",
            "callback",
            "target",
            "dest",
            "destination",
            "goto",
            "continue",
            "forward",
            "back",
        ],
    );
    let lower = input.name.to_ascii_lowercase();
    if leads_somewhere {
        values.extend([json!("/"), json!("http://example.com/")]);
    } else if lower.ends_with("id") {
        values.extend([number(1), number(2)]);
    } else if !lower.contains("email") {
        values.extend([number(1), number(10)]);
        values.push(if typed { json!(true) } else { json!("true") });
    }
    let made_up = json!(guess(&input.name));
    let mut distinct: Vec<Value> = Vec::new();
    for value in values {
        if value != made_up && !distinct.contains(&value) {
            distinct.push(value);
        }
    }
    distinct
}

/// Sets of values to try in turn: first every made-up value changed at once, then one at a
/// time, for where one of the made-up values was already right.
pub(crate) fn variants(config: &ProjectConfig, sample: &Sample, inputs: &[Input]) -> Vec<Values> {
    let lists: Vec<(String, Vec<Value>)> = inputs
        .iter()
        .filter(|input| match input.location {
            ParamLocation::Path => !sample.params.contains_key(&input.name),
            ParamLocation::Query => !sample.query.contains_key(&input.name),
            ParamLocation::Body => sample.body.is_none(),
            // A header or cookie the app insists on is more likely a credential than a value.
            ParamLocation::Header | ParamLocation::Cookie | ParamLocation::File => false,
        })
        .filter(|input| !is_credential(&input.name))
        .map(|input| (input.key(), others(config, input)))
        .collect();
    let rounds = lists.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
    let together = (0..rounds).map(|k| {
        lists
            .iter()
            .filter_map(|(key, values)| Some((key.clone(), values.get(k)?.clone())))
            .collect::<Values>()
    });
    let singly = (0..rounds).flat_map(|k| {
        lists
            .iter()
            .filter_map(move |(key, values)| Some([(key.clone(), values.get(k)?.clone())].into()))
    });
    let mut out: Vec<Values> = Vec::new();
    for values in together.chain(singly) {
        if out.len() == MAX_VARIANTS {
            break;
        }
        if !out.contains(&values) {
            out.push(values);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, location: ParamLocation) -> Input {
        Input {
            name: name.into(),
            location,
        }
    }

    #[test]
    fn names_split_into_words() {
        for name in ["returnTo", "return_to", "return-to", "body.return.to"] {
            assert!(words(name).ends_with(&["return".into(), "to".into()]));
        }
    }

    #[test]
    fn a_password_is_recognised_and_a_look_alike_is_not() {
        let asks = |name| asks_for_a_secret(&[input(name, ParamLocation::Body)]);
        for name in [
            "password",
            "newPassword",
            "user_pwd",
            "pin",
            "otp",
            "client_secret",
        ] {
            assert!(asks(name), "{name}");
        }
        for name in [
            "ping",
            "shipping",
            "passenger",
            "compass",
            "name",
            "footpath",
        ] {
            assert!(!asks(name), "{name}");
        }
    }

    #[test]
    fn only_made_up_values_that_prove_no_identity_are_changed() {
        let inputs = [
            input("id", ParamLocation::Path),
            input("q", ParamLocation::Query),
            input("reset_token", ParamLocation::Query),
            input("amount", ParamLocation::Body),
            input("x-shop", ParamLocation::Header),
            input("theme", ParamLocation::Cookie),
        ];
        let sample = Sample {
            params: [("id".into(), "7".into())].into(),
            ..Sample::default()
        };
        let all = variants(&ProjectConfig::default(), &sample, &inputs);
        let keys: std::collections::BTreeSet<&str> = all
            .iter()
            .flat_map(|v| v.keys().map(String::as_str))
            .collect();
        assert_eq!(keys, ["body:amount", "query:q"].into());
        // A body field keeps its type; a query value is text.
        assert_eq!(all[0]["body:amount"], json!(1));
        assert_eq!(all[0]["query:q"], json!("1"));
        assert!(all.len() <= MAX_VARIANTS);
    }
}
