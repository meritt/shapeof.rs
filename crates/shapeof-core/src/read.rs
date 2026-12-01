mod number;

use std::borrow::Cow;

use crate::tree::{ARRAY, BOOLEAN, INTEGER, NULL, NUMBER, Node, OBJECT, STRING};
use crate::{Error, Outcome, format};

const DEPTH: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    Syntax { offset: usize, reason: &'static str },
    Deep,
    TooComplex,
}

#[derive(Clone, Copy)]
enum Frame {
    Object { stamp: u32, property: usize },
    Array,
}

impl Frame {
    fn close(self) -> u8 {
        match self {
            Self::Array => b']',
            Self::Object { .. } => b'}',
        }
    }
}

fn model_node<'a>(root: &'a mut Node, frames: &[Frame]) -> Option<&'a mut Node> {
    if frames.len() > crate::DEPTH + 1 {
        return None;
    }
    let mut node = root;
    for frame in frames {
        node = match *frame {
            Frame::Array => node.items.as_deref_mut()?,
            Frame::Object { property, .. } => &mut node.props[property].node,
        };
    }
    Some(node)
}

#[derive(Debug, Default)]
pub struct Examples {
    pub root: Node,
    pub documents: usize,
    pub depth: usize,
}

struct Reader<'a> {
    text: &'a str,
    bytes: &'a [u8],
    index: usize,
    serial: u32,
    depth: usize,
}

fn char_len(lead: u8) -> usize {
    match lead {
        0x00..0xC0 => 1,
        0xC0..0xE0 => 2,
        0xE0..0xF0 => 3,
        _ => 4,
    }
}

fn is_identifier_start(char: char) -> bool {
    char == '$' || char == '_' || unicode_ident::is_xid_start(char)
}

fn is_identifier_part(char: char) -> bool {
    matches!(char, '$' | '\u{200C}' | '\u{200D}') || unicode_ident::is_xid_continue(char)
}

fn is_js_space(char: char) -> bool {
    matches!(
        char,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StringUse {
    Property,
    Format,
    Skip,
}

fn unescape(raw: &str, usage: StringUse) -> Result<String, usize> {
    let mut high_surrogate = None;
    let mut units: Vec<u16> = Vec::with_capacity(raw.len());
    let mut rest = raw;

    let push = |units: &mut Vec<u16>, text: &str| units.extend(text.encode_utf16());
    let mut push_code = |units: &mut Vec<u16>, code: u32, offset: usize| {
        if let Some(char) = char::from_u32(code) {
            let mut buffer = [0; 2];

            units.extend_from_slice(char.encode_utf16(&mut buffer));
        } else if code <= 0xFFFF {
            if usage == StringUse::Property {
                match high_surrogate.take() {
                    Some((index, first)) if code < 0xDC00 || index + 1 != units.len() => return Err(first),
                    Some(_) => {}
                    None if code >= 0xDC00 => return Err(offset),
                    None => high_surrogate = Some((units.len(), offset)),
                }
            }
            units.push(code as u16);
        }
        Ok(())
    };
    let hex = |text: &str| u32::from_str_radix(text, 16).ok();

    while let Some(position) = rest.find('\\') {
        let offset = raw.len() - rest.len() + position;
        push(&mut units, &rest[..position]);
        rest = &rest[position + 1..];

        let Some(char) = rest.chars().next() else {
            units.push(u16::from(b'\\'));
            break;
        };
        let after = &rest[char.len_utf8()..];

        match char {
            'u' | 'U' if after.starts_with('{') => {
                let length = after[1..].bytes().take_while(u8::is_ascii_hexdigit).count();

                if length > 0 && after.as_bytes().get(length + 1) == Some(&b'}') {
                    let code = after[1..=length]
                        .chars()
                        .try_fold(0_u32, |code, digit| code.checked_mul(16)?.checked_add(digit.to_digit(16)?));

                    if let Some(code) = code.filter(|code| *code <= 0x10_FFFF) {
                        push_code(&mut units, code, offset)?;
                    }

                    rest = &after[length + 2..];
                    continue;
                }

                units.push(char as u16);
                rest = after;
            }
            'u' | 'U' if after.len() >= 4 && after.as_bytes()[..4].iter().all(u8::is_ascii_hexdigit) => {
                push_code(&mut units, hex(&after[..4]).unwrap_or(0), offset)?;
                rest = &after[4..];
            }
            'x' | 'X' if after.len() >= 2 && after.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit) => {
                push_code(&mut units, hex(&after[..2]).unwrap_or(0), offset)?;
                rest = &after[2..];
            }
            '\r' => rest = after.strip_prefix('\n').unwrap_or(after),
            '\n' | '\u{2028}' | '\u{2029}' => rest = after,
            _ => {
                let escaped = match char {
                    'b' => '\u{08}',
                    'f' => '\u{0C}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'v' => '\u{0B}',
                    '0' => '\0',
                    other => other,
                };

                push(&mut units, escaped.encode_utf8(&mut [0; 4]));
                rest = after;
            }
        }
    }

    push(&mut units, rest);
    if let Some((_, offset)) = high_surrogate {
        return Err(offset);
    }
    Ok(String::from_utf16_lossy(&units))
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, serial: u32) -> Self {
        Self { text, bytes: text.as_bytes(), index: 0, serial, depth: 0 }
    }

    fn byte(&self) -> Option<u8> {
        self.bytes.get(self.index).copied()
    }

    fn fail<T>(&self, reason: &'static str) -> Result<T, Failure> {
        Err(Failure::Syntax { offset: self.index.min(self.bytes.len()), reason })
    }

    fn ended(&self, reason: &'static str) -> &'static str {
        if self.index >= self.bytes.len() {
            "пример обрывается раньше времени"
        } else {
            reason
        }
    }

    fn space(&self) -> usize {
        let rest = &self.bytes[self.index.min(self.bytes.len())..];

        match rest {
            [b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C, ..] => 1,
            [0xC2, 0xA0, ..] => 2,
            [0xEF, 0xBB, 0xBF, ..] | [0xE2, 0x80, 0xA8 | 0xA9, ..] => 3,
            _ => 0,
        }
    }

    fn skip(&mut self) -> Result<(), Failure> {
        loop {
            loop {
                let length = self.space();

                if length == 0 {
                    break;
                }

                self.index += length;
            }

            if self.byte() != Some(b'/') {
                return Ok(());
            }

            match self.bytes.get(self.index + 1) {
                Some(b'/') => {
                    self.index = self.text[self.index..].find('\n').map_or(self.bytes.len(), |end| self.index + end);
                }
                Some(b'*') => match self.text[self.index + 2..].find("*/") {
                    Some(end) => self.index += end + 4,
                    None => return self.fail("комментарий не закрыт"),
                },
                _ => return Ok(()),
            }
        }
    }

    fn string(&mut self, usage: StringUse) -> Result<Cow<'a, str>, Failure> {
        let quote = self.bytes[self.index];

        self.index += 1;

        let start = self.index;
        let mut escaped = false;

        while let Some(byte) = self.byte() {
            if byte == quote {
                let raw = &self.text[start..self.index];

                self.index += 1;
                if escaped && usage != StringUse::Skip {
                    let decoded = unescape(raw, usage).map_err(|offset| Failure::Syntax {
                        offset: start + offset,
                        reason: "непарный суррогат в имени свойства",
                    })?;
                    return Ok(Cow::Owned(decoded));
                }
                return Ok(Cow::Borrowed(raw));
            }

            if byte == b'\n' || byte == b'\r' {
                break;
            }

            if byte == b'\\' {
                escaped = true;
                self.index += if self.bytes[self.index + 1..].starts_with(b"\r\n") {
                    3
                } else {
                    1 + self.bytes.get(self.index + 1).map_or(1, |lead| char_len(*lead))
                };
            } else {
                self.index += 1;
            }
        }

        self.fail("строка не закрыта кавычкой")
    }

    fn digits(&self, mut at: usize, accept: impl Fn(u8) -> bool) -> usize {
        while self.bytes.get(at).is_some_and(|byte| accept(*byte)) {
            at += 1;
        }

        at
    }

    fn number(&self) -> Option<usize> {
        let bytes = self.bytes;
        let mut at = self.index;

        if matches!(bytes.get(at), Some(b'+' | b'-')) {
            at += 1;
        }

        let rest = &bytes[at.min(bytes.len())..];
        let prefixed = |letters: &[u8], accept: fn(u8) -> bool| {
            rest.len() > 2 && rest[0] == b'0' && letters.contains(&rest[1]) && (accept(rest[2]) || rest[2] == b'_')
        };
        let decimal = |byte: u8| byte.is_ascii_digit() || byte == b'_';

        if rest.starts_with(b"Infinity") {
            at += 8;
        } else if rest.starts_with(b"NaN") {
            at += 3;
        } else if prefixed(b"xX", |byte| byte.is_ascii_hexdigit()) {
            at = self.digits(at + 2, |byte| byte.is_ascii_hexdigit() || byte == b'_');
        } else if prefixed(b"oO", |byte| (b'0'..=b'7').contains(&byte)) {
            at = self.digits(at + 2, |byte| (b'0'..=b'7').contains(&byte) || byte == b'_');
        } else if prefixed(b"bB", |byte| byte == b'0' || byte == b'1') {
            at = self.digits(at + 2, |byte| byte == b'0' || byte == b'1' || byte == b'_');
        } else {
            if rest.first().is_some_and(u8::is_ascii_digit) {
                at = self.digits(at + 1, decimal);

                if bytes.get(at) == Some(&b'.') {
                    at = self.digits(at + 1, decimal);
                }
            } else if rest.first() == Some(&b'.') && rest.get(1).is_some_and(u8::is_ascii_digit) {
                at = self.digits(at + 2, decimal);
            } else {
                return None;
            }

            if matches!(bytes.get(at), Some(b'e' | b'E')) {
                let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));

                if bytes.get(at + 1 + sign).is_some_and(u8::is_ascii_digit) {
                    at = self.digits(at + 1 + sign, |byte| byte.is_ascii_digit());
                }
            }
        }

        if bytes.get(at) == Some(&b'n') {
            at += 1;
        }

        Some(at)
    }

    fn identifier(&self) -> Option<usize> {
        let rest = &self.text[self.index..];
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;

        if !is_identifier_start(first) {
            return None;
        }

        let end = chars.find(|(_, char)| !is_identifier_part(*char)).map_or(rest.len(), |(at, _)| at);

        Some(self.index + end)
    }

    fn key(&mut self, keep: bool) -> Result<Cow<'a, str>, Failure> {
        if matches!(self.byte(), Some(b'"' | b'\'')) {
            return self.string(StringUse::Property);
        }

        if let Some(end) = self.identifier() {
            let name = &self.text[self.index..end];

            self.index = end;
            return Ok(Cow::Borrowed(name));
        }

        if let Some(end) = self.number() {
            let name =
                if keep { number::key(&self.text[self.index..end]).ok_or(Failure::TooComplex)? } else { String::new() };

            self.index = end;
            return Ok(Cow::Owned(name));
        }

        self.fail(self.ended("ожидалось имя свойства"))
    }

    fn separator(&mut self, close: u8, reason: &'static str) -> Result<(), Failure> {
        self.skip()?;

        if self.byte() == Some(b',') {
            self.index += 1;
            self.skip()
        } else if self.byte() == Some(close) {
            Ok(())
        } else {
            self.fail(self.ended(reason))
        }
    }

    fn scalar(&mut self, node: Option<&mut Node>) -> Result<(), Failure> {
        if matches!(self.byte(), Some(b'"' | b'\'')) {
            let usage =
                if node.as_deref().is_some_and(Node::wants_format) { StringUse::Format } else { StringUse::Skip };
            let text = self.string(usage)?;
            if let Some(node) = node {
                node.types |= STRING;
                if usage == StringUse::Format {
                    node.add_format(format::of(&text));
                }
            }
            return Ok(());
        }
        if let Some(end) = self.number() {
            if let Some(node) = node {
                node.types |= if number::integer(&self.text[self.index..end]) { INTEGER } else { NUMBER };
            }
            self.index = end;
            return Ok(());
        }
        let Some((kind, end)) = self.identifier().and_then(|end| {
            let kind = match &self.text[self.index..end] {
                "true" | "false" => BOOLEAN,
                "null" | "undefined" => NULL,
                _ => return None,
            };
            Some((kind, end))
        }) else {
            return self.fail(self.ended("ожидалось значение: строка, число, объект, массив, true, false или null"));
        };
        if let Some(node) = node {
            node.types |= kind;
        }
        self.index = end;
        Ok(())
    }

    fn value(&mut self, root: &mut Node, remaining: &mut usize) -> Result<(), Failure> {
        let mut frames = Vec::new();
        loop {
            let depth = frames.len() + usize::from(matches!(self.byte(), Some(b'{' | b'[')));
            if depth > DEPTH {
                return Err(Failure::Deep);
            }
            self.depth = self.depth.max(depth);
            let node = model_node(root, &frames);
            let mut completed = false;
            match self.byte() {
                Some(b'{') => {
                    self.serial += 1;
                    if let Some(node) = node {
                        node.types |= OBJECT;
                        node.objects += 1;
                    }
                    frames.push(Frame::Object { stamp: self.serial, property: 0 });
                }
                Some(b'[') => {
                    if let Some(node) = node {
                        node.types |= ARRAY;
                        if node.items.is_none() {
                            *remaining = remaining.checked_sub(1).ok_or(Failure::TooComplex)?;
                            node.items = Some(Box::default());
                        }
                    }
                    frames.push(Frame::Array);
                }
                _ => {
                    self.scalar(node)?;
                    completed = true;
                }
            }
            if !completed {
                self.index += 1;
                self.skip()?;
            }
            loop {
                let Some(&frame) = frames.last() else {
                    return Ok(());
                };
                let close = frame.close();
                if completed {
                    let reason = match frame {
                        Frame::Array => "ожидалась запятая или «]»",
                        Frame::Object { .. } => "ожидалась запятая или «}»",
                    };
                    self.separator(close, reason)?;
                }
                if self.byte() == Some(close) {
                    self.index += 1;
                    frames.pop();
                    completed = true;
                    continue;
                }
                if let Frame::Object { stamp, .. } = frame {
                    let depth = frames.len();
                    let keep = depth <= crate::DEPTH + 1;
                    let name = self.key(keep)?;
                    self.skip()?;
                    if self.byte() != Some(b':') {
                        return self.fail(self.ended("ожидалось двоеточие после имени свойства"));
                    }
                    self.index += 1;
                    self.skip()?;
                    if keep && let Some(parent) = model_node(root, &frames[..depth - 1]) {
                        let property = parent.prop_index(&name, stamp, remaining).ok_or(Failure::TooComplex)?;
                        frames[depth - 1] = Frame::Object { stamp, property };
                    }
                }
                break;
            }
        }
    }

    fn document(&mut self, node: &mut Node, remaining: &mut usize) -> Result<(), Failure> {
        self.skip()?;
        self.value(node, remaining)?;
        self.skip()?;

        if self.byte() == Some(b';') {
            self.index += 1;
            self.skip()?;
        }

        if self.index < self.bytes.len() {
            return self.fail("после данных остался лишний текст");
        }

        Ok(())
    }
}

fn position(text: &str, offset: usize, reason: &'static str) -> Error {
    let before = &text[..offset];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let end = text[start..].find('\n').map_or(text.len(), |at| start + at);

    Error {
        reason,
        line: before.bytes().filter(|byte| *byte == b'\n').count() + 1,
        column: text[start..offset].chars().count() + 1,
        source: text[start..end].to_owned(),
    }
}

fn lines(text: &str) -> Result<Option<Examples>, Outcome> {
    let mut examples = Examples::default();
    let mut remaining = crate::MAX_NODES - 1;
    let mut serial = 0;
    let mut offset = 0;

    for line in text.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        if js_trim(line).is_empty() {
            continue;
        }
        let mut reader = Reader::new(line, serial);
        match reader.document(&mut examples.root, &mut remaining) {
            Ok(()) => {}
            Err(Failure::Syntax { offset, reason }) if examples.documents > 0 => {
                return Err(Outcome::Invalid(position(text, start + offset, reason)));
            }
            Err(Failure::Syntax { .. }) => return Ok(None),
            Err(Failure::Deep) => return Err(Outcome::Deep),
            Err(Failure::TooComplex) => return Err(Outcome::TooComplex),
        }
        serial = reader.serial;
        examples.documents += 1;
        examples.depth = examples.depth.max(reader.depth);
    }
    Ok(Some(examples))
}

pub fn read(text: &str) -> Result<Examples, Outcome> {
    let mut root = Node::default();
    let mut reader = Reader::new(text, 0);
    let mut remaining = crate::MAX_NODES - 1;
    let (offset, reason) = match reader.document(&mut root, &mut remaining) {
        Ok(()) => return Ok(Examples { root, documents: 1, depth: reader.depth }),
        Err(Failure::Syntax { offset, reason }) => (offset, reason),
        Err(Failure::Deep) => return Err(Outcome::Deep),
        Err(Failure::TooComplex) => return Err(Outcome::TooComplex),
    };
    drop(root);
    if js_trim(text).contains('\n')
        && let Some(examples) = lines(text)?
    {
        return Ok(examples);
    }
    Err(Outcome::Invalid(position(text, offset, reason)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> (usize, usize, &'static str) {
        let Err(Outcome::Invalid(error)) = read(text) else { panic!("expected syntax error") };

        (error.line, error.column, error.reason)
    }

    #[test]
    fn exact_literals() {
        let names = read("{9007199254740992n: 1, 9007199254740993n: 2, 0x20000000000003n: 3}").unwrap();
        assert_eq!(
            names.root.props.iter().map(|p| p.name.as_ref()).collect::<Vec<_>>(),
            ["9007199254740992", "9007199254740993", "9007199254740995"]
        );
        for text in ["1.0000000000000001", "1000000000000000.01", "1e-99999999999999999999"] {
            assert_eq!(read(text).unwrap().root.types, NUMBER, "{text}");
        }
        for text in ["1.00", "0.0e-99999999999999999999", "0.0100e2", "100e-2", "2e99999999999999999999"] {
            assert_eq!(read(text).unwrap().root.types, INTEGER, "{text}");
        }
    }

    #[test]
    fn parses_and_drops_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let nested = |depth| format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
                let wrapped = format!("[{{a:{}}}]", nested(63));
                for target in [crate::Target::OpenAi, crate::Target::Anthropic] {
                    assert!(matches!(crate::infer(&wrapped, target), crate::Outcome::Schema { .. }));
                }
                assert_eq!(crate::infer(&wrapped, crate::Target::Plain), crate::Outcome::Deep);
                assert!(matches!(crate::infer(&nested(64), crate::Target::Plain), crate::Outcome::Schema { .. }));
                for depth in [65, DEPTH, DEPTH + 1] {
                    assert_eq!(crate::infer(&nested(depth), crate::Target::Plain), crate::Outcome::Deep);
                }
                let objects = |depth| format!("{}0{}", "{a:".repeat(depth), "}".repeat(depth));
                assert!(matches!(crate::infer(&objects(64), crate::Target::Plain), crate::Outcome::Schema { .. }));
                assert_eq!(crate::infer(&objects(DEPTH), crate::Target::Plain), crate::Outcome::Deep);
                for (open, close) in [("[", "]"), ("{a:", "}")] {
                    let empty = |depth| format!("{}{{}}{}", open.repeat(depth - 1), close.repeat(depth - 1));
                    assert!(matches!(crate::infer(&empty(64), crate::Target::Plain), crate::Outcome::Schema { .. }));
                    assert_eq!(crate::infer(&empty(65), crate::Target::Plain), crate::Outcome::Deep);
                    assert_eq!(read(&empty(DEPTH)).unwrap().depth, DEPTH);
                    assert!(matches!(read(&empty(DEPTH + 1)), Err(crate::Outcome::Deep)));
                }
                let records = format!("{}\n{{x:}}", nested(DEPTH));
                assert_eq!(
                    error(&records),
                    (2, 4, "ожидалось значение: строка, число, объект, массив, true, false или null")
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn escapes_as_javascript() {
        let unescape = |raw: &str| super::unescape(raw, StringUse::Format).unwrap();
        assert_eq!(unescape(r"a\nb\tc"), "a\nb\tc");
        assert_eq!(unescape(r"A\x42\u{1F600}"), "AB😀");
        assert_eq!(unescape(r"😀"), "😀");
        assert_eq!(unescape(r"\q\'\B"), "q'B");
        assert_eq!(unescape("a\\\r\nb"), "ab");
        assert_eq!(unescape(r"\u{110000}!"), "!");
        assert_eq!(unescape(r"\uZZ"), "uZZ");
    }

    #[test]
    fn surrogate_diagnostics_follow_the_escaped_name() {
        let reason = "непарный суррогат в имени свойства";
        for name in [r"\uD800x\uDC00", r"\uD800\uD800", r"\u{dc00}"] {
            let text = format!(r#"{{"{name}":1}}"#);
            assert_eq!(error(&text), (1, 3, reason));
        }
        let deep = format!(r#"{}{{"\uD800":0}}{}"#, "[".repeat(66), "]".repeat(66));
        assert_eq!(error(&deep), (1, 69, reason));
        assert!(read(r#"{"value":"\uD800","\\uD800":true}"#).is_ok());
    }

    #[test]
    fn loose_text() {
        let examples =
            read("// comment\n{ a: 1, 'b': [1, 2,], /* c */ 0x10: NaN, $d: undefined, e: +.5, ok: true, };").unwrap();
        let names: Vec<&str> = examples.root.props.iter().map(|prop| &*prop.name).collect();

        assert_eq!(names, ["a", "b", "16", "$d", "e", "ok"]);
        assert_eq!(examples.documents, 1);
    }

    #[test]
    fn json_lines() {
        let examples = read("{\"a\": 1}\n\n{\"a\": 2, \"b\": 3}\r\n").unwrap();

        assert_eq!(examples.documents, 2);
        assert_eq!(examples.root.objects, 2);
        assert_eq!(
            error("{\"a\": 1}\n{\"a\": }"),
            (2, 7, "ожидалось значение: строка, число, объект, массив, true, false или null")
        );
        assert_eq!(error("{\"a\": 1\n{\"b\": 2}"), (2, 1, "ожидалась запятая или «}»"));
    }

    #[test]
    fn errors_point_at_the_place() {
        assert_eq!(error("{\"a\" 1}"), (1, 6, "ожидалось двоеточие после имени свойства"));
        assert_eq!(error("{\"a\": \"б\nв\"}"), (1, 9, "строка не закрыта кавычкой"));
        assert_eq!(error("[1, 2"), (1, 6, "пример обрывается раньше времени"));
        assert_eq!(error("{} x"), (1, 4, "после данных остался лишний текст"));
        assert_eq!(error("/* x"), (1, 1, "комментарий не закрыт"));
        assert_eq!(error("{,}"), (1, 2, "ожидалось имя свойства"));
        assert_eq!(error("[1 2]"), (1, 4, "ожидалась запятая или «]»"));
        assert_eq!(
            error("[\"ж\", nope]"),
            (1, 7, "ожидалось значение: строка, число, объект, массив, true, false или null")
        );
        assert!(matches!(read(&format!("{}{}", "[".repeat(1002), "]".repeat(1002))), Err(Outcome::Deep)));
    }
}
