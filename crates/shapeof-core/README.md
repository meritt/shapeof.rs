# shapeof-core

Infer a JSON Schema from a JSON document, examples pasted from JavaScript, or one document per line. Choose plain Draft 2020-12, `OpenAI` or Anthropic output. The library performs no I/O and stores no state between calls. Threads can call it independently.

```rust
use shapeof_core::{infer, Outcome, Target};

let Outcome::Schema { text, notes } = infer(r#"{"items":[1,2]}"#, Target::Plain) else {
    panic!("expected a schema");
};
assert!(text.contains(r#""type": "integer""#));
assert_eq!(notes.schema_depth, 2);
```

A syntax error gives a one-based line and column in Unicode scalar values. The parser checks up to 1,000 nesting levels. Schema inference permits 64 nested object or array containers, including empty containers. A scalar has depth zero. A single list of objects supplies separate examples to the `OpenAI` and Anthropic profiles. The input limit is 1,000,000 UTF-16 code units. The inferred tree can contain 16,384 nodes including the root and array item nodes. Binary, octal and hexadecimal bigint property names admit up to 16,384 significant bits for conversion to decimal. A complete report can occupy up to 2 MiB of UTF-8. Each limit is inclusive. See [`Outcome`] for refusals and [`Notes`] for schema metrics.

[`Outcome`]: https://docs.rs/shapeof-core/latest/shapeof_core/enum.Outcome.html
[`Notes`]: https://docs.rs/shapeof-core/latest/shapeof_core/struct.Notes.html
