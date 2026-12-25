//! Resolve static node membership for both the sandbox and the overwrite hook.
//! The live path uses the controller's already-resolved member lists.
use fancy_regex::RegexBuilder;
use serde_yaml::{Mapping, Value};
use std::collections::HashSet;

const MAX_FILTER_BYTES: usize = 8192;
const MAX_PARTS: usize = 16;

// Mihomo separates alternatives with a backtick. Compile one at a time.
// A filter we cannot evaluate is never permission to include every node.
fn matching(pattern: &str, candidates: &HashSet<String>) -> Option<HashSet<String>> {
    if pattern.len() > MAX_FILTER_BYTES {
        return None;
    }
    let mut hits = HashSet::new();
    for (index, part) in pattern.split('`').enumerate() {
        if index >= MAX_PARTS || part.is_empty() {
            return None;
        }
        let re = RegexBuilder::new(part)
            .backtrack_limit(50_000)
            .max_prog_size(16_384)
            .delegate_size_limit(2 << 20)
            .delegate_dfa_size_limit(128 << 10)
            .build()
            .ok()?;
        for name in candidates {
            if name.len() > 1024 {
                return None;
            }
            if re.is_match(name).ok()? {
                hits.insert(name.clone());
            }
        }
    }
    Some(hits)
}

pub fn allowed(
    group: &Mapping,
    leaves: &HashSet<String>,
    has_providers: bool,
) -> Option<HashSet<String>> {
    let all = group.get("include-all").and_then(Value::as_bool) == Some(true);
    if group.contains_key("use")
        || group.contains_key("exclude-type")
        || (has_providers && all)
        || group.get("include-all-providers").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let mut result = HashSet::new();
    if let Some(value) = group.get("proxies") {
        for entry in value.as_sequence()? {
            let name = entry.as_str()?;
            if leaves.contains(name) {
                result.insert(name.to_owned());
            }
        }
    }
    if all || group.get("include-all-proxies").and_then(Value::as_bool) == Some(true) {
        match group.get("filter").map(Value::as_str).unwrap_or(Some(""))? {
            "" => result.extend(leaves.iter().cloned()),
            expr => result.extend(matching(expr, leaves)?),
        }
    }
    if let Some(value) = group.get("exclude-filter") {
        let expr = value.as_str()?;
        if !expr.is_empty() {
            let removed = matching(expr, &result)?;
            result.retain(|n| !removed.contains(n));
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regression_filters_bound_both_inclusion_and_exclusion() {
        let nodes: HashSet<_> = ["A", "B", "AB", "C", "D"].into_iter().map(String::from).collect();
        let group: Mapping = serde_yaml::from_str(
            "include-all: true\nfilter: '(?i)^(?!AB)a|(?<!A)b$`^C$'\nexclude-filter: '^C$'\n",
        ).unwrap();
        assert_eq!(allowed(&group, &nodes, false).unwrap(), HashSet::from(["A".into(), "B".into()]));
        assert!(allowed(&group, &nodes, true).is_none());
        assert!(matching("(", &nodes).is_none());
        assert!(matching(&"x".repeat(MAX_FILTER_BYTES + 1), &nodes).is_none());
    }
}
