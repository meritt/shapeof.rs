#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

mod emit;
mod format;
mod json;
mod read;
mod tree;

use std::fmt::{self, Write};

pub use emit::{Notes, Target};

/// Maximum inferred object and array nesting after unwrapping provider examples.
pub const DEPTH: usize = 64;
/// Maximum input length in UTF-16 code units, inclusive.
pub const MAX_INPUT_UTF16: usize = 1_000_000;
/// Maximum inferred shape-tree nodes, including the root and array item nodes.
pub const MAX_NODES: usize = 16_384;
/// Maximum serialized UTF-8 report length in bytes, inclusive.
pub const MAX_REPORT_BYTES: usize = 2 * 1024 * 1024;

/// Where the syntax of an example first prevents inference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Human-readable parser diagnostic in Russian.
    pub reason: &'static str,
    /// One-based line of the original input.
    pub line: usize,
    /// One-based column in Unicode scalar values.
    pub column: usize,
    /// Text of the complete source line, without its line feed.
    pub source: String,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}: {}", self.line, self.column, self.reason)
    }
}

impl std::error::Error for Error {}

/// Result of inferring one schema from a document or JSON Lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A schema and the observations used by the site.
    Schema {
        /// Pretty-printed JSON Schema.
        text: String,
        /// Schema metrics and unconstrained array items.
        notes: Notes,
    },
    /// The example contains a syntax error.
    Invalid(Error),
    /// The parser or the effective inferred shape exceeded its depth limit.
    Deep,
    /// The input exceeded [`MAX_INPUT_UTF16`].
    TooLarge,
    /// The shape or the serialized report exceeded its budget.
    TooComplex,
}

/// Infers the shape shared by all examples using the selected conventions.
///
/// Calls are independent and may run concurrently. Only the supplied text is read.
#[must_use]
pub fn infer(text: &str, target: Target) -> Outcome {
    if text.len() > MAX_INPUT_UTF16 && text.encode_utf16().take(MAX_INPUT_UTF16 + 1).count() > MAX_INPUT_UTF16 {
        return Outcome::TooLarge;
    }

    let examples = match read::read(text) {
        Ok(examples) => examples,
        Err(outcome) => return bounded(outcome),
    };

    let root = &examples.root;
    let items = root.items.as_deref().filter(|items| items.types == tree::OBJECT);
    let list = examples.documents == 1 && target != Target::Plain && root.types == tree::ARRAY;
    let (root, depth) = match items {
        Some(items) if list => (items, examples.depth - 1),
        _ => (root, examples.depth),
    };
    if depth > DEPTH {
        return Outcome::Deep;
    }
    let Some((schema, notes)) = emit::emit(root, target) else { return Outcome::TooComplex };
    let Some(text) = json::pretty(&schema) else { return Outcome::TooComplex };
    bounded(Outcome::Schema { text, notes })
}

struct ReportSize(usize);

impl Write for ReportSize {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > MAX_REPORT_BYTES - self.0 {
            return Err(fmt::Error);
        }
        self.0 += text.len();
        Ok(())
    }
}

fn bounded(outcome: Outcome) -> Outcome {
    if write_report(&outcome, &mut ReportSize(0)).is_ok() { outcome } else { Outcome::TooComplex }
}

fn write_report(outcome: &Outcome, out: &mut impl Write) -> fmt::Result {
    match outcome {
        Outcome::Schema { text, notes } => {
            out.write_str("{\"schema\":")?;
            json::quote(text, out)?;
            out.write_str(",\"notes\":{\"empty\":[")?;

            for (index, path) in notes.empty.iter().enumerate() {
                out.write_str(if index > 0 { ",[" } else { "[" })?;
                for (at, part) in path.iter().enumerate() {
                    if at > 0 {
                        out.write_char(',')?;
                    }
                    json::quote(part, out)?;
                }
                out.write_char(']')?;
            }

            write!(
                out,
                "],\"unionNodes\":{},\"optional\":{},\"schemaDepth\":{},\"properties\":{},\"names\":{},\"rootObject\":{}}}}}",
                notes.union_nodes, notes.optional, notes.schema_depth, notes.properties, notes.names, notes.root_object
            )
        }
        Outcome::Invalid(error) => {
            out.write_str("{\"error\":{\"reason\":")?;
            json::quote(error.reason, out)?;
            write!(out, ",\"line\":{},\"column\":{},\"source\":", error.line, error.column)?;
            json::quote(&error.source, out)?;
            out.write_str("}}")
        }
        Outcome::Deep => out.write_str("{\"error\":\"depth\"}"),
        Outcome::TooLarge => out.write_str("{\"error\":\"too_large\"}"),
        Outcome::TooComplex => out.write_str("{\"error\":\"too_complex\"}"),
    }
}

/// Returns the compact UTF-8 JSON report used by the C ABI.
///
/// Reports carry either a schema and notes, a syntax diagnostic, or a resource-limit code.
#[must_use]
pub fn report(text: &str, target: Target) -> String {
    infer(text, target).report()
}

impl Outcome {
    /// Serializes this outcome in the compact JSON format used by the C ABI.
    #[must_use]
    pub fn report(&self) -> String {
        let mut out = String::new();
        write_report(self, &mut out).expect("writing to a String is infallible");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema(text: &str, target: Target) -> String {
        match infer(text, target) {
            Outcome::Schema { text, .. } => text,
            other => panic!("{other:?}"),
        }
    }

    fn notes(text: &str, target: Target) -> Notes {
        match infer(text, target) {
            Outcome::Schema { notes, .. } => notes,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn openai_makes_every_property_required() {
        let text = r#"[{"id": 1, "name": "a", "tags": []}, {"id": 2.5, "tags": ["x"], "seen": "2026-10-27"}]"#;

        assert_eq!(
            schema(text, Target::OpenAi),
            r#"{
  "type": "object",
  "properties": {
    "id": {
      "type": "number"
    },
    "name": {
      "type": ["string", "null"]
    },
    "tags": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "seen": {
      "type": ["string", "null"],
      "format": "date"
    }
  },
  "required": ["id", "name", "tags", "seen"],
  "additionalProperties": false
}"#
        );
    }

    #[test]
    fn anthropic_keeps_optional_properties() {
        let text = "{\"a\": 1, \"b\": {\"c\": \"https://simonenko.xyz/\"}}\n{\"a\": null}";
        let notes = notes(text, Target::Anthropic);

        assert_eq!(notes.optional, 1);
        assert_eq!(notes.union_nodes, 1);
        assert!(notes.root_object);
        assert!(schema(text, Target::Anthropic).contains("\"format\": \"uri\""));
        assert!(!schema(text, Target::OpenAi).contains("\"uri\""));
    }

    #[test]
    fn plain_keeps_a_list_root() {
        let text = r#"[{"a": 1}, {"a": 2}]"#;
        let plain = schema(text, Target::Plain);

        assert!(
            plain.starts_with(
                "{\n  \"$schema\": \"https://json-schema.org/draft/2020-12/schema\",\n  \"type\": \"array\""
            )
        );
        assert!(!plain.contains("additionalProperties"));
        assert!(!notes(text, Target::Plain).root_object);
        assert!(notes(text, Target::OpenAi).root_object);
    }

    #[test]
    fn empty_arrays_are_reported() {
        let found = notes(r#"{"a": {"b": []}, "c": [[]]}"#, Target::Anthropic);

        assert_eq!(found.empty, [vec!["a", "b", "[]"], vec!["c", "[]", "[]"]]);
        assert_eq!(found.schema_depth, 3);
        assert_eq!(found.properties, 3);
    }

    #[test]
    fn mixed_types_become_any_of() {
        let text = r#"[{"v": 1}, {"v": "x"}, {"v": {"w": true}}, {"v": [1]}]"#;
        let found = schema(text, Target::Anthropic);

        assert!(found.contains("\"anyOf\": ["));
        assert!(found.contains("\"type\": [\"string\", \"integer\"]"));
    }

    #[test]
    fn depth_is_limited() {
        let deep = format!("{}{}", "[".repeat(64), "]".repeat(64));
        let deeper = format!("{}{}", "[".repeat(65), "]".repeat(65));
        let list = format!("[{{\"a\": {}{}}}]", "[".repeat(63), "]".repeat(63));

        assert!(matches!(infer(&deep, Target::Plain), Outcome::Schema { .. }));
        assert_eq!(infer(&deeper, Target::Plain), Outcome::Deep);
        assert!(matches!(infer(&list, Target::OpenAi), Outcome::Schema { .. }));
        assert_eq!(infer(&list, Target::Plain), Outcome::Deep);
    }

    #[test]
    fn reports_as_json() {
        assert_eq!(
            report("{\"a\" 1}", Target::OpenAi),
            "{\"error\":{\"reason\":\"ожидалось двоеточие после имени свойства\",\"line\":1,\"column\":6,\"source\":\"{\\\"a\\\" 1}\"}}"
        );
        assert!(report("{\"a\": []}", Target::OpenAi).ends_with(
            "\"notes\":{\"empty\":[[\"a\",\"[]\"]],\"unionNodes\":0,\"optional\":0,\"schemaDepth\":2,\"properties\":1,\"names\":1,\"rootObject\":true}}"
        ));
    }
}
