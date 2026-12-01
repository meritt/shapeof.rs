use crate::MAX_REPORT_BYTES;
use crate::format::Format;
use crate::json::Value;
use crate::tree::{ARRAY, BOOLEAN, INTEGER, NULL, NUMBER, Node, OBJECT, STRING};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Schema dialect and rules for required and nullable properties.
pub enum Target {
    /// `OpenAI` structured outputs.
    OpenAi,
    /// Anthropic structured outputs.
    Anthropic,
    /// JSON Schema Draft 2020-12.
    Plain,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
/// Observations about the generated schema.
pub struct Notes {
    /// Paths to array items whose type could not be inferred.
    pub empty: Vec<Vec<String>>,
    /// Number of generated schema nodes with `anyOf` or an array of types.
    pub union_nodes: usize,
    /// Number of properties that the schema permits to be absent.
    pub optional: usize,
    /// Maximum object and array nesting of the described values. Scalars have depth zero.
    pub schema_depth: usize,
    /// Number of property definitions in the schema.
    pub properties: usize,
    /// Sum of the lengths of the defined property names in UTF-16 code units.
    pub names: usize,
    /// Whether the output schema describes an object at its root.
    pub root_object: bool,
}

const ORDER: [(u8, &str); 7] = [
    (OBJECT, "object"),
    (ARRAY, "array"),
    (STRING, "string"),
    (INTEGER, "integer"),
    (NUMBER, "number"),
    (BOOLEAN, "boolean"),
    (NULL, "null"),
];

struct Context<'a> {
    target: Target,
    notes: Notes,
    path: Vec<&'a str>,
    empty_bytes: usize,
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn allowed(target: Target, format: Format) -> bool {
    target != Target::OpenAi || format != Format::Uri
}

impl<'a> Context<'a> {
    fn emit(&mut self, node: &'a Node, nullable: bool) -> Option<Value> {
        let mut types = node.types;

        if types & NUMBER != 0 {
            types &= !INTEGER;
        }

        if nullable {
            types |= NULL;
        }

        if types == 0 {
            self.empty_bytes += self.path.iter().map(|part| part.len()).sum::<usize>();
            if self.empty_bytes > MAX_REPORT_BYTES {
                return None;
            }
            self.notes.empty.push(self.path.iter().map(|part| (*part).to_owned()).collect());
            return Some(if self.target == Target::OpenAi {
                Value::Map(vec![("type".into(), text("string"))])
            } else {
                Value::Map(vec![])
            });
        }

        if types & (OBJECT | ARRAY) != 0 {
            self.notes.schema_depth = self.notes.schema_depth.max(self.path.len() + 1);
        }

        let mut schemas = Vec::new();

        if types & OBJECT != 0 {
            schemas.push(self.object(node)?);
        }

        if types & ARRAY != 0 {
            schemas.push(self.array(node)?);
        }

        let simple: Vec<&str> = ORDER
            .iter()
            .filter(|(bit, _)| bit & types != 0 && bit & (OBJECT | ARRAY) == 0)
            .map(|(_, name)| *name)
            .collect();

        if !simple.is_empty() {
            let kind = if let [one] = simple[..] {
                text(one)
            } else {
                Value::List(simple.iter().map(|name| text(name)).collect())
            };
            let mut schema = vec![("type".to_owned(), kind)];

            if types & STRING != 0
                && let crate::tree::Shared::One(format) = node.format
                && allowed(self.target, format)
            {
                schema.push(("format".into(), text(format.name())));
            }

            schemas.push(Value::Map(schema));
        }

        self.notes.union_nodes += usize::from(simple.len() > 1) + usize::from(schemas.len() > 1);

        Some(if schemas.len() == 1 {
            schemas.remove(0)
        } else {
            Value::Map(vec![("anyOf".into(), Value::List(schemas))])
        })
    }

    fn object(&mut self, node: &'a Node) -> Option<Value> {
        let all = self.target == Target::OpenAi;
        let mut properties = Vec::with_capacity(node.props.len());
        let mut required = Vec::new();

        for prop in &node.props {
            let always = prop.count == node.objects;

            self.notes.properties += 1;
            self.notes.names += prop.name.encode_utf16().count();
            self.path.push(&prop.name);

            let schema = self.emit(&prop.node, all && !always)?;

            self.path.pop();
            properties.push((prop.name.to_string(), schema));

            if always || all {
                required.push(text(&prop.name));
            } else {
                self.notes.optional += 1;
            }
        }

        let mut schema = vec![
            ("type".to_owned(), text("object")),
            ("properties".to_owned(), Value::Map(properties)),
            ("required".to_owned(), Value::List(required)),
        ];

        if self.target != Target::Plain {
            schema.push(("additionalProperties".into(), Value::Bool(false)));
        }

        Some(Value::Map(schema))
    }

    fn array(&mut self, node: &'a Node) -> Option<Value> {
        self.path.push("[]");

        let schema = self.emit(node.items.as_deref()?, false)?;

        self.path.pop();
        Some(Value::Map(vec![("type".into(), text("array")), ("items".into(), schema)]))
    }
}

pub fn emit(root: &Node, target: Target) -> Option<(Value, Notes)> {
    let mut context = Context { target, notes: Notes::default(), path: Vec::new(), empty_bytes: 0 };
    let body = context.emit(root, false)?;
    let mut notes = context.notes;

    notes.root_object = root.types == OBJECT;

    let schema = match (target, body) {
        (Target::Plain, Value::Map(entries)) => {
            let mut all = vec![("$schema".to_owned(), text("https://json-schema.org/draft/2020-12/schema"))];

            all.extend(entries);
            Value::Map(all)
        }
        (_, body) => body,
    };

    Some((schema, notes))
}
