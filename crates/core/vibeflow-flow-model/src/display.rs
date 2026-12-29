//! Conditional display of node parameters (`show` / `hide`), reimplemented from the observable
//! behaviour described in `COMPOSANTS_UI/COMPOSANTS_SAISIE_NOEUDS.md` (`showHideInputs`).
//!
//! Rules for a condition `{path: comparison}` evaluated against the node inputs (declared defaults
//! applied first; `$index` in `path` is replaced by the array index):
//! * ground value is an array → intersection / membership test;
//! * comparison is an array → membership of the ground value;
//! * comparison is a string → equality or regular-expression match;
//! * boolean / number / object → strict equality.
//! `show` hides the parameter when the test fails; `hide` hides it when the test succeeds.

use crate::InputParam;
use serde_json::{Map, Value};

/// Reads a dotted / indexed path (`a.b[0].c`, `conditions[2].type`) from the inputs.
pub fn get_path<'a>(root: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut segments = Vec::new();
    for part in path.split('.') {
        let mut rest = part;
        if let Some(i) = rest.find('[') {
            segments.push(Seg::Key(&rest[..i]));
            rest = &rest[i..];
            while let Some(stripped) = rest.strip_prefix('[') {
                let end = stripped.find(']').unwrap_or(stripped.len());
                if let Ok(n) = stripped[..end].parse::<usize>() {
                    segments.push(Seg::Index(n));
                } else {
                    segments.push(Seg::Key(&stripped[..end]));
                }
                rest = stripped.get(end + 1..).unwrap_or("");
            }
        } else {
            segments.push(Seg::Key(rest));
        }
    }
    let mut it = segments.into_iter().filter(|s| !matches!(s, Seg::Key("")));
    let first = match it.next()? {
        Seg::Key(k) => root.get(k)?,
        Seg::Index(_) => return None,
    };
    let mut cur = first;
    for seg in it {
        cur = match (seg, cur) {
            (Seg::Key(k), Value::Object(m)) => m.get(k)?,
            (Seg::Index(i), Value::Array(a)) => a.get(i)?,
            _ => return None,
        };
    }
    Some(cur)
}

enum Seg<'a> {
    Key(&'a str),
    Index(usize),
}

fn string_matches(pattern: &str, value: &Value) -> bool {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    if pattern == text {
        return true;
    }
    // JavaScript `new RegExp(pattern).test(value)`; an invalid pattern never matches.
    regex_lite::Regex::new(pattern)
        .map(|r| r.is_match(&text))
        .unwrap_or(false)
}

fn condition_holds(comparison: &Value, ground: &Value) -> bool {
    // A string that looks like a JSON array is parsed first (multi-options are stored as strings).
    let parsed;
    let ground = match ground {
        Value::String(s) if s.starts_with('[') && s.ends_with(']') => {
            parsed = serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
            if parsed.is_array() { &parsed } else { ground }
        }
        _ => ground,
    };
    match ground {
        Value::Array(items) => match comparison {
            Value::Array(cmp) => cmp.iter().any(|c| items.contains(c)),
            Value::String(p) => items.iter().any(|v| string_matches(p, v)),
            other => items.contains(other),
        },
        _ => match comparison {
            Value::Array(cmp) => cmp.contains(ground),
            Value::String(p) => string_matches(p, ground),
            Value::Bool(_) | Value::Number(_) => comparison == ground,
            Value::Object(_) => comparison == ground,
            Value::Null => ground.is_null(),
        },
    }
}

/// Inputs with declared defaults applied for parameters that have no value yet.
pub fn inputs_with_defaults(
    params: &[InputParam],
    inputs: &Map<String, Value>,
) -> Map<String, Value> {
    let mut merged = inputs.clone();
    for p in params {
        if let Some(d) = &p.default {
            if !merged.contains_key(&p.name) {
                merged.insert(p.name.clone(), d.clone());
            }
        }
    }
    merged
}

/// Returns `true` when the parameter is displayed for the given inputs.
pub fn is_displayed(param: &InputParam, inputs: &Map<String, Value>, index: Option<usize>) -> bool {
    let check = |conds: &Map<String, Value>, show: bool| -> bool {
        for (path, comparison) in conds {
            let path = match index {
                Some(i) => path.replace("$index", &i.to_string()),
                None => path.clone(),
            };
            let ground = get_path(inputs, &path)
                .cloned()
                .unwrap_or(Value::String(String::new()));
            let holds = condition_holds(comparison, &ground);
            if show && !holds {
                return false;
            }
            if !show && holds {
                return false;
            }
        }
        true
    };
    if let Some(show) = &param.show {
        if !check(show, true) {
            return false;
        }
    }
    if let Some(hide) = &param.hide {
        if !check(hide, false) {
            return false;
        }
    }
    true
}

/// Evaluates every parameter and sets its `display` flag (mirror of `showHideInputs`).
pub fn apply_display(params: &mut [InputParam], inputs: &Map<String, Value>, index: Option<usize>) {
    let effective = inputs_with_defaults(params, inputs);
    for p in params.iter_mut() {
        p.display = Some(is_displayed(p, &effective, index));
    }
}

/// Applies the default value of every visible parameter that has no value (`applyVisibleInputDefaults`).
pub fn apply_visible_defaults(params: &[InputParam], inputs: &mut Map<String, Value>) {
    let effective = inputs_with_defaults(params, inputs);
    for p in params {
        if is_displayed(p, &effective, None) && !inputs.contains_key(&p.name) {
            if let Some(d) = &p.default {
                inputs.insert(p.name.clone(), d.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn param(v: Value) -> InputParam {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn show_by_string_and_regex() {
        let p = param(
            json!({"name":"x","label":"X","type":"string","show":{"agentModel":"chatOpenAI"}}),
        );
        let inputs = json!({"agentModel":"chatOpenAI"})
            .as_object()
            .unwrap()
            .clone();
        assert!(is_displayed(&p, &inputs, None));
        let inputs = json!({"agentModel":"chatOllama"})
            .as_object()
            .unwrap()
            .clone();
        assert!(!is_displayed(&p, &inputs, None));
        let p = param(json!({"name":"x","show":{"agentModel":"chat(OpenAI|Ollama)"}}));
        assert!(is_displayed(&p, &inputs, None));
    }

    #[test]
    fn show_by_bool_and_index() {
        let p = param(json!({"name":"w","show":{"agentEnableMemory":true}}));
        let inputs = json!({"agentEnableMemory":false})
            .as_object()
            .unwrap()
            .clone();
        assert!(!is_displayed(&p, &inputs, None));
        let p = param(json!({"name":"v","show":{"conditions[$index].type":"number"}}));
        let inputs = json!({"conditions":[{"type":"string"},{"type":"number"}]})
            .as_object()
            .unwrap()
            .clone();
        assert!(!is_displayed(&p, &inputs, Some(0)));
        assert!(is_displayed(&p, &inputs, Some(1)));
    }

    #[test]
    fn hide_with_array_ground() {
        let p = param(json!({"name":"x","hide":{"tools":["a","b"]}}));
        let inputs = json!({"tools":"[\"b\"]"}).as_object().unwrap().clone();
        assert!(!is_displayed(&p, &inputs, None));
    }

    #[test]
    fn defaults_are_used_for_conditions() {
        let params: Vec<InputParam> = serde_json::from_value(json!([
            {"name":"mode","type":"options","default":"a"},
            {"name":"onlyA","type":"string","show":{"mode":"a"},"default":"x"}
        ]))
        .unwrap();
        let mut inputs = Map::new();
        apply_visible_defaults(&params, &mut inputs);
        assert_eq!(inputs.get("mode"), Some(&json!("a")));
        assert_eq!(inputs.get("onlyA"), Some(&json!("x")));
    }
}
