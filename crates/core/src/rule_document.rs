//! Rule editing that isolates malformed entries and retains untouched TOML.
use crate::automation::{self as auto, ProcessTarget, Rule, RuleIssue};
use crate::toml_rules::{self, Entry, Output};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

fn decode_process(table: &Table) -> Result<ProcessTarget, String> {
    Ok(ProcessTarget {
        kind: toml_rules::req_str(table, "match")?,
        executable: toml_rules::req_str(table, "executable")?,
        path: toml_rules::opt_str(table, "path")?,
    })
}

fn decode_processes(table: &Table) -> Result<Vec<ProcessTarget>, String> {
    match table.get("processes") {
        None => Ok(Vec::new()),
        Some(Item::ArrayOfTables(tables)) => tables.iter().map(decode_process).collect(),
        Some(item) => {
            let array = item
                .as_array()
                .ok_or_else(|| "invalid type for `processes`: expected array".to_string())?;
            array
                .iter()
                .map(|value| {
                    let inline = value.as_inline_table().ok_or_else(|| {
                        "invalid element in `processes`: expected table".to_string()
                    })?;
                    decode_process(&inline.clone().into_table())
                })
                .collect()
        }
    }
}

fn decode_rule(table: &Table) -> Result<Rule, String> {
    Ok(Rule {
        id: toml_rules::req_str(table, "id")?,
        name: toml_rules::req_str(table, "name")?,
        enabled: toml_rules::req_bool(table, "enabled")?,
        action: toml_rules::req_str(table, "action")?,
        trigger: toml_rules::req_str(table, "trigger")?,
        time: toml_rules::opt_str(table, "time")?,
        end_time: toml_rules::opt_str(table, "end_time")?,
        date: toml_rules::opt_str(table, "date")?,
        days: toml_rules::opt_str_vec(table, "days")?,
        process_logic: toml_rules::opt_str(table, "process_logic")?,
        processes: decode_processes(table)?,
        keep_screen_on: toml_rules::opt_bool(table, "keep_screen_on", false)?,
        idle_minutes: toml_rules::opt_i32(table, "idle_minutes")?,
        warning_seconds: toml_rules::opt_i32(table, "warning_seconds")?,
        blocked_policy: toml_rules::opt_str(table, "blocked_policy")?,
        max_wait_minutes: toml_rules::opt_i32(table, "max_wait_minutes")?,
        battery_level: toml_rules::opt_i32(table, "battery_level")?,
    })
}

fn decode(tables: &[Entry]) -> (Vec<Rule>, Vec<RuleIssue>) {
    let mut parse_errors = Vec::new();
    let raw: Vec<Rule> = tables
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let Some(table) = &entry.table else {
                parse_errors.push((index, "entry must be a table".into()));
                return Rule::default();
            };
            match decode_rule(table) {
                Ok(rule) => rule,
                Err(error) => {
                    parse_errors.push((index, error));
                    Rule {
                        id: table.get("id").and_then(Item::as_str).unwrap_or("").into(),
                        name: table
                            .get("name")
                            .and_then(Item::as_str)
                            .unwrap_or("")
                            .into(),
                        ..Default::default()
                    }
                }
            }
        })
        .collect();
    let (normalized, mut issues) = auto::prepare_rules(&raw);
    for (index, error) in parse_errors {
        issues.retain(|i| i.index != index);
        issues.push(RuleIssue {
            index,
            rule_id: normalized[index].id.clone(),
            message: format!("automation_rules[{index}]: {error}"),
        });
    }
    issues.sort_by_key(|i| i.index);
    (auto::runtime_rules(normalized, &issues), issues)
}

pub fn read(document: &DocumentMut) -> Result<(Vec<Rule>, Vec<RuleIssue>), String> {
    Ok(decode(&toml_rules::tables(document, "automation_rules")?))
}

fn encoded(rule: &Rule) -> Result<Table, String> {
    let mut table = Table::new();
    table.insert("id", toml_edit::value(rule.id.as_str()));
    table.insert("name", toml_edit::value(rule.name.as_str()));
    table.insert("enabled", toml_edit::value(rule.enabled));
    table.insert("action", toml_edit::value(rule.action.as_str()));
    table.insert("trigger", toml_edit::value(rule.trigger.as_str()));
    toml_rules::insert_non_empty_str(&mut table, "time", &rule.time);
    toml_rules::insert_non_empty_str(&mut table, "end_time", &rule.end_time);
    toml_rules::insert_non_empty_str(&mut table, "date", &rule.date);
    toml_rules::insert_non_empty_str_vec(&mut table, "days", &rule.days);
    toml_rules::insert_non_empty_str(&mut table, "process_logic", &rule.process_logic);
    if !rule.processes.is_empty() {
        let mut processes = ArrayOfTables::new();
        for process in &rule.processes {
            let mut proc_table = Table::new();
            proc_table.insert("match", toml_edit::value(process.kind.as_str()));
            proc_table.insert("executable", toml_edit::value(process.executable.as_str()));
            toml_rules::insert_non_empty_str(&mut proc_table, "path", &process.path);
            processes.push(proc_table);
        }
        table.insert("processes", Item::ArrayOfTables(processes));
    }
    toml_rules::insert_true(&mut table, "keep_screen_on", rule.keep_screen_on);
    toml_rules::insert_non_zero_i32(&mut table, "idle_minutes", rule.idle_minutes);
    toml_rules::insert_non_zero_i32(&mut table, "warning_seconds", rule.warning_seconds);
    toml_rules::insert_non_empty_str(&mut table, "blocked_policy", &rule.blocked_policy);
    toml_rules::insert_non_zero_i32(&mut table, "max_wait_minutes", rule.max_wait_minutes);
    toml_rules::insert_non_zero_i32(&mut table, "battery_level", rule.battery_level);
    Ok(table)
}

/// Refuse stale edits, retain invalid untouched entries, and patch only the
/// fields changed by the user. Unrecognized keys belong to the user.
///
/// `proposed` must already be normalized (pass it through `prepare_rules`
/// first, as the editor does): `base` is compared against the normalized
/// decode of the document, so raw proposals would read as a permanent
/// external change.
pub fn update(document: &mut DocumentMut, base: &[Rule], proposed: &[Rule]) -> Result<(), String> {
    let existing = toml_rules::tables(document, "automation_rules")?;
    let (current, existing_issues) = decode(&existing);
    if current != base {
        return Err("automation_changed_external".into());
    }
    let (_, issues) = auto::prepare_rules(proposed);
    for issue in issues {
        if !current.iter().any(|old| old == &proposed[issue.index]) {
            return Err(issue.message);
        }
    }
    if current == proposed {
        return Ok(());
    }
    let mut output = Output::new(document, "automation_rules");
    for rule in proposed {
        if let Some(index) = current.iter().position(|old| old.id == rule.id) {
            if current[index] == *rule {
                output.unchanged(&existing[index]);
                continue;
            }
            let mut table = existing[index].table.clone().unwrap_or_default();
            let previous = encoded(&current[index])?;
            let next = encoded(rule)?;
            const KNOWN_KEYS: &[&str] = &[
                "id",
                "name",
                "enabled",
                "action",
                "trigger",
                "time",
                "end_time",
                "date",
                "days",
                "process_logic",
                "processes",
                "keep_screen_on",
                "idle_minutes",
                "warning_seconds",
                "blocked_policy",
                "max_wait_minutes",
                "battery_level",
            ];
            toml_rules::patch(
                &mut table,
                &previous,
                &next,
                existing_issues.iter().any(|issue| issue.index == index),
                KNOWN_KEYS,
            );
            output.push(table, true);
        } else {
            output.push(encoded(rule)?, false);
        }
    }
    document["automation_rules"] = output.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scalar_entry_does_not_disable_valid_inline_rules_or_disappear_on_save() {
        let mut doc: DocumentMut = r#"automation_rules = [
  { id = "valid", name = "test", enabled = true, action = "lock", trigger = "daily", time = "08:00", warning_seconds = 60 },
  "bad row", # retain this entry
]
"#.parse().unwrap();
        let (base, issues) = read(&doc).unwrap();
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(base[0].enabled);
        assert!(!base[1].enabled);
        let mut next = base.clone();
        next[0].name = "edited".into();
        update(&mut doc, &base, &next).unwrap();
        let text = doc.to_string();
        assert!(text.contains("\"bad row\", # retain this entry"));
        let parsed: DocumentMut = text.parse().unwrap();
        assert_eq!(read(&parsed).unwrap().0, next);
    }
    #[test]
    fn malformed_rule_is_isolated_and_unedited_text_survives_save() {
        let mut doc: DocumentMut = r#"custom = 42
[[automation_rules]]
id = "ok"
name = "original" # name note
enabled = true
action = "lock"
trigger = "daily"
time = "08:00"
warning_seconds = 60
custom_rule_key = "keep me"

# Broken entry must survive editing the other rule.
[[automation_rules]]
id = "bad"
name = "bad"
enabled = "not a boolean"
unknown = 123 # keep this
"#
        .parse()
        .unwrap();
        let (base, issues) = read(&doc).unwrap();
        assert_eq!(base.len(), 2);
        assert_eq!(issues.len(), 1);
        assert!(base[0].enabled);
        assert!(!base[1].enabled);
        let original_bad = doc["automation_rules"]
            .as_array_of_tables()
            .unwrap()
            .get(1)
            .unwrap()
            .to_string();
        let mut edits = base.clone();
        edits[0].name = "changed".into();
        update(&mut doc, &base, &edits).unwrap();
        let text = doc.to_string();
        assert!(text.contains("name = \"changed\" # name note"));
        assert!(text.contains("custom_rule_key = \"keep me\""));
        assert_eq!(
            doc["automation_rules"]
                .as_array_of_tables()
                .unwrap()
                .get(1)
                .unwrap()
                .to_string(),
            original_bad
        );
        assert_eq!(doc["custom"].as_integer(), Some(42));
        let saved = doc.to_string();
        assert_eq!(
            update(&mut doc, &base, &edits).unwrap_err(),
            "automation_changed_external"
        );
        assert_eq!(doc.to_string(), saved);
        let (new_base, _) = read(&doc).unwrap();
        let mut repaired = new_base.clone();
        repaired[1] = Rule {
            id: "bad".into(),
            name: "repaired".into(),
            ..repaired[0].clone()
        };
        update(&mut doc, &new_base, &repaired).unwrap();
        let (new_base, issues) = read(&doc).unwrap();
        assert!(issues.is_empty());
        assert!(new_base[1].enabled);
        assert!(doc.to_string().contains("unknown = 123 # keep this"));
        update(&mut doc, &new_base, &[]).unwrap();
        assert!(read(&doc).unwrap().0.is_empty());
    }

    #[test]
    fn full_field_rule_roundtrips_through_serialization() {
        // Every field set non-default: adding a Rule field must extend this
        // rule (compilation fails otherwise) so the TOML roundtrip stays
        // proven for the whole model.
        let rule = Rule {
            id: "full".into(),
            name: "full rule".into(),
            enabled: false,
            action: "shutdown".into(),
            trigger: "weekly".into(),
            time: "09:30".into(),
            end_time: "17:45".into(),
            date: "2026-01-02".into(),
            days: vec!["wed".into(), "mon".into()],
            process_logic: "any".into(),
            processes: vec![
                auto::ProcessTarget {
                    kind: "name".into(),
                    executable: "app.exe".into(),
                    path: String::new(),
                },
                auto::ProcessTarget {
                    kind: "path".into(),
                    executable: "tool.exe".into(),
                    path: "C:\\tools\\tool.exe".into(),
                },
            ],
            keep_screen_on: true,
            idle_minutes: 5,
            warning_seconds: 120,
            blocked_policy: "skip".into(),
            max_wait_minutes: 10,
            battery_level: 20,
        };
        let mut doc = DocumentMut::new();
        update(&mut doc, &[], std::slice::from_ref(&rule)).unwrap();
        let (expected, issues) = auto::prepare_rules(std::slice::from_ref(&rule));
        assert!(issues.is_empty(), "{issues:?}");
        let expected = auto::runtime_rules(expected, &issues);
        assert_eq!(read(&doc).unwrap().0, expected);
        let saved: DocumentMut = doc.to_string().parse().unwrap();
        assert_eq!(read(&saved).unwrap().0, expected);
    }

    #[test]
    fn inline_processes_roundtrip_and_typed_errors_are_isolated() {
        let mut doc: DocumentMut = r#"automation_rules = [
  { id = "inline-proc", name = "inline", enabled = true, action = "stay_awake", trigger = "process_running", process_logic = "any", processes = [{ match = "name", executable = "app.exe" }] },
  { id = "bad-int", name = "bad", enabled = true, action = "enable_idle", trigger = "process_running", idle_minutes = "not-a-number" },
]
"#
        .parse()
        .unwrap();
        let (base, issues) = read(&doc).unwrap();
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].message.contains("idle_minutes"));
        assert!(base[0].enabled);
        assert_eq!(base[0].processes.len(), 1);
        assert!(!base[1].enabled);

        let mut next = base.clone();
        next[0].name = "inline-edited".into();
        next[0].processes.push(auto::ProcessTarget {
            kind: "path".into(),
            executable: "tool.exe".into(),
            path: "C:\\tools\\tool.exe".into(),
        });
        update(&mut doc, &base, &next).unwrap();

        let saved: DocumentMut = doc.to_string().parse().unwrap();
        let (reloaded, reloaded_issues) = read(&saved).unwrap();
        assert_eq!(reloaded_issues.len(), 1, "{reloaded_issues:?}");
        assert_eq!(reloaded, next);
    }

    #[test]
    fn repairing_mistyped_optional_key_clears_it_while_preserving_unknown_keys() {
        let mut doc: DocumentMut = r#"[[automation_rules]]
id = "broken"
name = "Daily Lock"
enabled = true
action = "lock"
trigger = "daily"
time = "23:00"
days = "mon"
future_v3_flag = true
"#
        .parse()
        .unwrap();
        let (base, issues) = read(&doc).unwrap();
        assert_eq!(issues.len(), 1, "{issues:?}");
        let mut repaired = base.clone();
        repaired[0].enabled = true;
        repaired[0].name = "Daily Lock".into();
        repaired[0].action = auto::ACTION_LOCK.into();
        repaired[0].trigger = auto::TRIGGER_DAILY.into();
        repaired[0].time = "23:00".into();
        repaired[0].warning_seconds = 60;
        let (repaired, repaired_issues) = auto::prepare_rules(&repaired);
        assert!(repaired_issues.is_empty(), "{repaired_issues:?}");
        update(&mut doc, &base, &repaired).unwrap();
        let text = doc.to_string();
        assert!(
            text.contains("future_v3_flag = true"),
            "unknown future key must survive repair: {text}"
        );
        let saved: DocumentMut = text.parse().unwrap();
        let (reloaded, reloaded_issues) = read(&saved).unwrap();
        assert!(reloaded_issues.is_empty(), "{reloaded_issues:?}");
        assert_eq!(reloaded, repaired);
    }
}
