use std::fmt::Write;

use shapeof_core::{MAX_INPUT_UTF16, MAX_NODES, MAX_REPORT_BYTES, Outcome, Target, infer, report};

#[test]
fn input_limit_counts_utf16_code_units() {
    for ch in ['a', 'я', '😀'] {
        let value = ch.to_string().repeat((MAX_INPUT_UTF16 - 2) / ch.len_utf16());
        let document = format!(r#""{value}""#);
        assert_eq!(document.encode_utf16().count(), MAX_INPUT_UTF16);
        assert!(matches!(infer(&document, Target::Plain), Outcome::Schema { .. }));
        assert_eq!(infer(&format!(" {document}"), Target::Plain), Outcome::TooLarge);
    }
}

#[test]
fn structure_budget_counts_distinct_tree_nodes() {
    let mut object = String::from("{");
    for i in 0..MAX_NODES - 1 {
        if i > 0 {
            object.push(',');
        }
        write!(object, r#""p{i}":1"#).unwrap();
    }
    object.push('}');
    assert!(matches!(infer(&object, Target::Plain), Outcome::Schema { .. }));
    object.pop();
    object.push_str(r#","last":1}"#);
    assert_eq!(infer(&object, Target::Plain), Outcome::TooComplex);

    let repeated = format!("[{}{{}}]", r#"{"value":[],"id":1},"#.repeat(30_000));
    assert!(matches!(infer(&repeated, Target::Plain), Outcome::Schema { .. }));
}

#[test]
fn complete_report_budget_is_inclusive() {
    let key = "三".repeat(698_945);
    let examples = |suffix| format!("{{\"{key}{suffix}\":1}}\n{{}}");
    let at_limit = report(&examples(""), Target::Plain);
    assert_eq!(at_limit.len(), MAX_REPORT_BYTES);
    assert_eq!(infer(&examples("x"), Target::Plain), Outcome::TooComplex);
    assert!(matches!(infer("true", Target::Plain), Outcome::Schema { .. }));
}

#[test]
fn notes_paths_share_the_output_budget() {
    let key = "a".repeat(30_000);
    let leaves = (0..80).map(|n| format!(r#""p{n}":[]"#)).collect::<Vec<_>>().join(",");
    assert_eq!(infer(&format!(r#"{{"{key}":{{{leaves}}}}}"#), Target::Plain), Outcome::TooComplex);
}
