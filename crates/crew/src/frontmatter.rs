//! `---\nyaml\n---\nbody` documents (agent definitions).

use serde_yaml::{Mapping, Value};

pub fn parse(src: &str) -> (Mapping, String) {
    let rest = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"));
    if let Some(rest) = rest {
        for sep in ["\n---\n", "\n---\r\n", "\r\n---\r\n"] {
            if let Some(i) = rest.find(sep) {
                let data = serde_yaml::from_str::<Value>(&rest[..i])
                    .ok()
                    .and_then(|v| v.as_mapping().cloned())
                    .unwrap_or_default();
                return (data, rest[i + sep.len()..].to_string());
            }
        }
        if let Some(yaml) = rest.strip_suffix("\n---") {
            let data = serde_yaml::from_str::<Value>(yaml)
                .ok()
                .and_then(|v| v.as_mapping().cloned())
                .unwrap_or_default();
            return (data, String::new());
        }
    }
    (Mapping::new(), src.to_string())
}

/// Serialise; null and empty-string values are dropped.
pub fn stringify(data: Vec<(&str, Value)>, body: &str) -> String {
    let mut map = Mapping::new();
    for (k, v) in data {
        let empty = matches!(&v, Value::Null) || matches!(&v, Value::String(s) if s.is_empty());
        if !empty {
            map.insert(Value::String(k.to_string()), v);
        }
    }
    let yaml = serde_yaml::to_string(&map).unwrap_or_default();
    format!("---\n{}\n---\n{}\n", yaml.trim_end(), body.trim())
}

/// Parse a document into typed front matter plus body; broken or mismatched YAML gives `None` data.
pub fn parse_doc<T: serde::de::DeserializeOwned>(src: &str) -> (Option<T>, String) {
    let (map, body) = parse(src);
    (serde_yaml::from_value(Value::Mapping(map)).ok(), body)
}

/// String field of a front-matter mapping.
pub fn get_str<'a>(map: &'a Mapping, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str)
}

/// Parse `config.yaml` text: empty or null YAML is the default config; invalid YAML is an error.
pub fn parse_config(raw: &str) -> anyhow::Result<crate::types::ProjectConfig> {
    let cfg = serde_yaml::from_str::<Option<crate::types::ProjectConfig>>(raw)
        .map_err(|e| anyhow::anyhow!("invalid YAML in config.yaml: {e}"))?;
    Ok(cfg.unwrap_or_default())
}

/// Like `parse_config` but falls back to the default config on invalid YAML.
pub fn parse_config_lenient(raw: &str) -> crate::types::ProjectConfig {
    parse_config(raw).unwrap_or_default()
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn config_parsing_matches_old_inline_calls() {
        assert!(parse_config("").unwrap().enabled_agents.is_none());
        assert!(
            parse_config("# only a comment\n")
                .unwrap()
                .enabled_agents
                .is_none()
        );
        let c = parse_config("enabledAgents: [a, b]\n").unwrap();
        assert_eq!(
            c.enabled_agents.unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        let e = parse_config("enabledAgents: [").unwrap_err().to_string();
        assert!(e.starts_with("invalid YAML in config.yaml:"));
        assert!(
            parse_config_lenient("enabledAgents: [")
                .enabled_agents
                .is_none()
        );
    }

    #[test]
    fn doc_helpers() {
        let src = "---\nname: x\ncount: 2\n---\nbody\n";
        let (map, body) = parse(src);
        assert_eq!(get_str(&map, "name"), Some("x"));
        assert_eq!(get_str(&map, "count"), None);
        assert_eq!(body.trim(), "body");
        #[derive(serde::Deserialize)]
        struct F {
            name: String,
            count: u32,
        }
        let (f, b) = parse_doc::<F>(src);
        let f = f.unwrap();
        assert_eq!((f.name.as_str(), f.count, b.trim()), ("x", 2, "body"));
        assert!(parse_doc::<F>("no front matter").0.is_none());
    }
}
