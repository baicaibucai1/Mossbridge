use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct OsContext {
    pub name: String,
    pub arch: String,
    pub version: String,
}

impl Default for OsContext {
    fn default() -> Self {
        Self {
            name: "windows".to_string(),
            arch: "x86_64".to_string(),
            version: "10.0".to_string(),
        }
    }
}

pub fn rules_allow(
    rules: Option<&Value>,
    features: &HashMap<String, bool>,
    os: &OsContext,
) -> bool {
    let Some(rules) = rules.and_then(Value::as_array) else {
        return true;
    };

    if rules.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in rules {
        if rule_matches(rule, features, os) {
            allowed = rule
                .get("action")
                .and_then(Value::as_str)
                .is_some_and(|action| action == "allow");
        }
    }
    allowed
}

pub fn collect_arguments(
    value: &Value,
    features: &HashMap<String, bool>,
    os: &OsContext,
    substitutions: &HashMap<String, String>,
) -> Vec<String> {
    let mut result = Vec::new();
    let Some(items) = value.as_array() else {
        return result;
    };

    for item in items {
        if let Some(value) = item.as_str() {
            result.push(substitute(value, substitutions));
            continue;
        }

        if !item.is_object() || !rules_allow(item.get("rules"), features, os) {
            continue;
        }
        if let Some(value) = item.get("value") {
            append_value(value, substitutions, &mut result);
        }
    }

    result
}

fn append_value(value: &Value, substitutions: &HashMap<String, String>, result: &mut Vec<String>) {
    if let Some(value) = value.as_str() {
        result.push(substitute(value, substitutions));
    } else if let Some(values) = value.as_array() {
        for value in values {
            if let Some(value) = value.as_str() {
                result.push(substitute(value, substitutions));
            }
        }
    }
}

pub fn substitute(value: &str, substitutions: &HashMap<String, String>) -> String {
    let mut result = value.to_string();
    for (key, replacement) in substitutions {
        result = result.replace(&format!("${{{key}}}"), replacement);
    }
    result
}

fn rule_matches(rule: &Value, features: &HashMap<String, bool>, os: &OsContext) -> bool {
    if let Some(os_rule) = rule.get("os") {
        if os_rule
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name != os.name)
        {
            return false;
        }

        if os_rule
            .get("arch")
            .and_then(Value::as_str)
            .is_some_and(|arch| arch != os.arch)
        {
            return false;
        }

        // 1.20.1 does not use os.version rules. Keep the field visible so future
        // versions can add a regex check without changing the rule pipeline.
        let _ = os.version.as_str();
    }

    if let Some(features_rule) = rule.get("features").and_then(Value::as_object) {
        for (name, expected) in features_rule {
            let expected = expected.as_bool().unwrap_or(false);
            let actual = features.get(name).copied().unwrap_or(false);
            if actual != expected {
                return false;
            }
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::{OsContext, rules_allow};
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn windows_rule_is_allowed() {
        let rules = json!([{ "action": "allow", "os": { "name": "windows" } }]);
        assert!(rules_allow(
            Some(&rules),
            &HashMap::new(),
            &OsContext::default()
        ));
    }

    #[test]
    fn osx_rule_is_not_allowed_on_windows() {
        let rules = json!([{ "action": "allow", "os": { "name": "osx" } }]);
        assert!(!rules_allow(
            Some(&rules),
            &HashMap::new(),
            &OsContext::default()
        ));
    }
}
