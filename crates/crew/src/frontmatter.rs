//! `---\nyaml\n---\nbody` documents (agent definitions).

use serde_yaml::{Mapping, Value};

pub fn parse(src: &str) -> (Mapping, String) {
    let rest = src.strip_prefix("---\n").or_else(|| src.strip_prefix("---\r\n"));
    if let Some(rest) = rest {
        for sep in ["\n---\n", "\n---\r\n", "\r\n---\r\n"] {
            if let Some(i) = rest.find(sep) {
                let data = serde_yaml::from_str::<Value>(&rest[..i]).ok().and_then(|v| v.as_mapping().cloned()).unwrap_or_default();
                return (data, rest[i + sep.len()..].to_string());
            }
        }
        if let Some(yaml) = rest.strip_suffix("\n---") {
            let data = serde_yaml::from_str::<Value>(yaml).ok().and_then(|v| v.as_mapping().cloned()).unwrap_or_default();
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
