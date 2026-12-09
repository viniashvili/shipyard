//! Which effort levels each Claude model accepts (`claude --effort <level>`).

use anyhow::{Result, bail};

/// Effort levels Claude accepts, lowest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

const ALL: &[&str] = &EFFORT_LEVELS;
const NO_XHIGH: &[&str] = &["low", "medium", "high", "max"];
const NONE: &[&str] = &[];

/// Effort levels per model. Adding a model = one line here plus the matching entry in crates/shipyard-ui/src/models.rs.
/// A key matches a model id when it equals it or the id continues with `-` (dated ids, minor versions);
/// the first match wins, so keep more specific keys above their prefixes. Unknown ids accept every level.
const EFFORT_SUPPORT: &[(&str, &[&str])] = &[
    ("claude-fable-5", ALL),
    ("claude-opus-5", ALL),
    ("claude-sonnet-5", ALL),
    ("claude-opus-4-8", ALL),
    ("claude-opus-4-7", ALL),
    ("claude-opus-4-6", NO_XHIGH),
    ("claude-sonnet-4-6", NO_XHIGH),
    ("claude-haiku-4-5", NONE),
    ("claude-opus-4", NONE),
    ("claude-sonnet-4", NONE),
    ("claude-3", NONE),
    ("opus", ALL),
    ("sonnet", ALL),
    ("haiku", NONE),
];

/// Whether `s` is a known effort level.
pub fn is_effort_level(s: &str) -> bool {
    EFFORT_LEVELS.contains(&s)
}

/// Levels `model` accepts; a trailing `[1m]`-style suffix is ignored.
pub fn supported_efforts(model: &str) -> &'static [&'static str] {
    let lower = model.to_lowercase();
    let base = lower.split('[').next().unwrap_or(&lower);
    EFFORT_SUPPORT
        .iter()
        .find(|(key, _)| {
            base == *key
                || base
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with('-'))
        })
        .map(|(_, levels)| *levels)
        .unwrap_or(ALL)
}

/// The effort to actually send: only a valid level the model supports.
pub fn effective_effort(model: &str, effort: Option<&str>) -> Option<String> {
    effort
        .filter(|e| is_effort_level(e) && supported_efforts(model).contains(e))
        .map(str::to_string)
}

/// None or "" means unset; anything but a known level is an error.
pub fn validate_effort(effort: Option<&str>) -> Result<Option<String>> {
    match effort {
        None | Some("") => Ok(None),
        Some(e) if is_effort_level(e) => Ok(Some(e.to_string())),
        Some(e) => bail!(
            "effort must be one of {} (got \"{e}\")",
            EFFORT_LEVELS.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_effort_by_model() {
        assert_eq!(
            effective_effort("opus", Some("high")).as_deref(),
            Some("high")
        );
        assert_eq!(
            effective_effort("claude-haiku-4-5-20251001", Some("high")),
            None
        );
        assert_eq!(effective_effort("claude-sonnet-4-6", Some("xhigh")), None);
        assert_eq!(
            effective_effort("claude-sonnet-4-6", Some("high")).as_deref(),
            Some("high")
        );
        assert_eq!(
            effective_effort("my-custom-model", Some("xhigh")).as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            effective_effort("sonnet[1m]", Some("max")).as_deref(),
            Some("max")
        );
        assert_eq!(effective_effort("opus", None), None);
        assert_eq!(effective_effort("opus", Some("bogus")), None);
        assert_eq!(effective_effort("haiku", Some("low")), None);
        assert_eq!(effective_effort("claude-opus-4-1", Some("low")), None);
        assert_eq!(
            effective_effort("claude-opus-4-8", Some("xhigh")).as_deref(),
            Some("xhigh")
        );
    }

    #[test]
    fn validate() {
        assert_eq!(validate_effort(None).unwrap(), None);
        assert_eq!(validate_effort(Some("")).unwrap(), None);
        assert_eq!(
            validate_effort(Some("max")).unwrap().as_deref(),
            Some("max")
        );
        let e = validate_effort(Some("turbo")).unwrap_err().to_string();
        assert_eq!(
            e,
            "effort must be one of low, medium, high, xhigh, max (got \"turbo\")"
        );
        assert!(validate_effort(Some("High")).is_err());
    }
}
