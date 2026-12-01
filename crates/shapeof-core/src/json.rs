use std::fmt::{self, Write};

use crate::MAX_REPORT_BYTES;

const LINE: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Text(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
}

pub fn quote(text: &str, out: &mut impl Write) -> fmt::Result {
    out.write_char('"')?;
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        let escaped = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            8 => "\\b",
            12 => "\\f",
            10 => "\\n",
            13 => "\\r",
            9 => "\\t",
            0..=31 => {
                out.write_str(&text[start..index])?;
                write!(out, "\\u{byte:04x}")?;
                start = index + 1;
                continue;
            }
            _ => continue,
        };
        out.write_str(&text[start..index])?;
        out.write_str(escaped)?;
        start = index + 1;
    }
    out.write_str(&text[start..])?;
    out.write_char('"')
}

fn inline(items: &[Value]) -> Option<String> {
    let mut line = String::from("[");

    for (index, item) in items.iter().enumerate() {
        let Value::Text(text) = item else {
            return None;
        };

        if text.contains('"') || text.encode_utf16().take(LINE + 1).count() > LINE {
            return None;
        }

        if index > 0 {
            line.push_str(", ");
        }

        quote(text, &mut line).ok()?;
        if line.encode_utf16().count() >= LINE {
            return None;
        }
    }

    line.push(']');
    Some(line)
}

fn write(value: &Value, indent: usize, out: &mut BoundedText) -> fmt::Result {
    let pad = |out: &mut BoundedText, depth: usize| {
        writeln!(out)?;
        write!(out, "{:width$}", "", width = depth)
    };

    match value {
        Value::Bool(flag) => out.write_str(if *flag { "true" } else { "false" })?,
        Value::Text(text) => quote(text, out)?,
        Value::List(items) if items.is_empty() => out.write_str("[]")?,
        Value::Map(entries) if entries.is_empty() => out.write_str("{}")?,
        Value::List(items) => {
            if let Some(line) = inline(items) {
                return out.write_str(&line);
            }

            out.write_char('[')?;

            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.write_char(',')?;
                }

                pad(out, indent + 2)?;
                write(item, indent + 2, out)?;
            }

            pad(out, indent)?;
            out.write_char(']')?;
        }
        Value::Map(entries) => {
            out.write_char('{')?;

            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.write_char(',')?;
                }

                pad(out, indent + 2)?;
                quote(key, out)?;
                out.write_str(": ")?;
                write(item, indent + 2, out)?;
            }

            pad(out, indent)?;
            out.write_char('}')?;
        }
    }
    Ok(())
}

struct BoundedText(String);

impl Write for BoundedText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > MAX_REPORT_BYTES - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

pub fn pretty(value: &Value) -> Option<String> {
    let mut out = BoundedText(String::new());
    write(value, 0, &mut out).ok()?;
    Some(out.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn writes_like_json_stringify() {
        let value = Value::Map(vec![
            ("type".into(), Value::List(vec![text("string"), text("null")])),
            ("required".into(), Value::List(vec![])),
            ("properties".into(), Value::Map(vec![])),
            ("say \"hi\"\n".into(), Value::List(vec![text("a\"b"), text("c")])),
        ]);

        assert_eq!(
            pretty(&value).unwrap(),
            "{\n  \"type\": [\"string\", \"null\"],\n  \"required\": [],\n  \"properties\": {},\n  \"say \\\"hi\\\"\\n\": [\n    \"a\\\"b\",\n    \"c\"\n  ]\n}"
        );
    }

    #[test]
    fn long_lists_stay_in_a_column() {
        let names: Vec<Value> = (0..10).map(|index| text(&format!("property{index}"))).collect();

        assert!(pretty(&Value::List(names)).unwrap().starts_with("[\n  \"property0\","));
    }
}
