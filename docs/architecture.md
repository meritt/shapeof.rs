# Architecture

Shapeof builds a JSON Schema from example values for the generator on simonenko.su. Input, inferred schema and syntax diagnostics stay in the calling process. The Rust crate has no I/O or unsafe code. C, JavaScript and Swift adapt one operation. The site owns the Worker, loading, timeouts, storage policy and presentation.

## From examples to a schema

The reader folds values into a shape tree. Each distinct property and each array item shape has a node. Repeated records update the same nodes. Properties retain their order of first appearance. Along with the observed types, the tree records the number of objects carrying each property and the string format shared by every observation. The reader tries a document first, then individual JSON Lines when applicable.

The reader also accepts single quotes, unquoted or numeric property names, comments, trailing commas, a final semicolon, `undefined`, `NaN`, `Infinity` and JavaScript number literals. Decimal JSON values are classified from their digits and exponent. Numerically integral values can yield `integer`, including `1.5e1`. Ordinary numeric property names follow JavaScript Number spelling. A BigInt property name preserves its exact integer value.

| Target | Root of a single list of objects | Required properties | Other choices |
|---|---|---|---|
| `plain` | Array | Seen in every example | Draft 2020-12, extra object properties permitted |
| `openai` | Item shape | All | Missing properties allow null, empty arrays default to string items, URI format omitted |
| `anthropic` | Item shape | Seen in every example | Missing properties remain optional |

Both provider profiles close emitted objects with `additionalProperties: false`. Only `plain` promises to validate the strict JSON examples as supplied. Format inference is conservative. For instance, two fragment delimiters in an HTTP address leave its type as a plain string. Schema text has deterministic property order and two-space indentation.

## Notes and diagnostics

| Public field | Meaning |
|---|---|
| `empty` | Paths, as arrays of segments, to item schemas inferred from empty arrays. The `[]` segment denotes array items. |
| `schemaDepth` | Maximum object and array nesting in the values described by the emitted schema. A scalar has depth zero. Each container adds one. `anyOf` adds no level. |
| `unionNodes` | Number of schema nodes containing `anyOf` or an array-valued `type`. A branch with its own type union counts once as well. |
| `optional` | Number of emitted properties that can be absent. |
| `properties`, `names` | Number of property definitions, and the sum of their name lengths in UTF-16 code units. |
| `rootObject` | Whether the emitted root describes an object. |

Property names must decode to Unicode scalar values. An unpaired surrogate in an escaped property name yields a syntax error at the escape. A valid pair and its literal character identify the same property. A syntax error carries the reason in Russian, the source line, and one-based line and column. Columns count Unicode code points. A subsequent request can reuse the instance after a domain error.

## Resource limits

| Resource | Inclusive limit | Refusal |
|---|---:|---|
| Input in UTF-16 code units | 1,000,000 | `too_large` |
| Reader nesting | 1,000 | `depth` |
| Effective schema nesting | 64 | `depth` |
| Distinct shape nodes | 16,384 | `too_complex` |
| Encoded report in UTF-8 | 2 MiB | `too_complex` |
| Significant bits of a nondecimal BigInt property name | 16,384 | `too_complex` |

The entry point checks input length first. The reader then checks syntax, actual container nesting and new nodes as it consumes the input. A node is charged once for the root, each new property and each new array item shape. After reading, a provider's outer array of object examples is removed before checking effective depth. The encoded size budget covers the complete report, including notes or a syntax diagnostic.

These release-build measurements used a fresh Wasm instance for each input and the `plain` profile. The initial linear memory was 1,114,112 bytes. The peak below is the size reached by exported Wasm memory, including the input and output buffers. Host JavaScript allocations are measured separately by the runtime.

| Input | UTF-16 units | Encoded report (bytes) | Peak linear memory (bytes) |
|---|---:|---:|---:|
| Object with 16,383 different integer properties | 169,104 | 1,174,012 | 7,995,392 |
| List of 40,000 records with the same two properties | 760,001 | 490 | 1,900,544 |
| Array of 333,333 empty arrays | 1,000,000 | 293 | 2,162,688 |
| Optional long CJK property at the exact report limit | 698,954 | 2,097,152 | 15,794,176 |

On arm64 macOS with Node 26.13.1 and Binaryen 133, the 0.2.0 Wasm file is 128,146 bytes. The JS and Wasm files separately compressed at gzip level 9 total 70,015 bytes, up from 63,758 bytes for 0.1.0 (113,181 bytes of Wasm). The new binary includes bounded parsing and output, exact conversion of numeric keys and component-specific validation. A 100-record example (7,881 UTF-16 units, plain profile) took 3.64 ms for compile, load and first inference, and 0.084 ms for a warm call. The same measurements on 0.1.0 were 3.09 ms and 0.123 ms. These figures use medians from five independent Node processes with 101 warm calls per process. Network and page rendering are outside this measurement.

## ABI and adapters

The native ABI uses UTF-8. The caller lends the input for the call and supplies writable, correctly aligned storage for the report. After argument checks, an input over 3,000,000 bytes receives `too_large` before the ABI reads it. All other inputs undergo UTF-8 validation and the core's UTF-16 length check. `shapeof_infer` returns a call status in the report. The caller releases a populated report with `shapeof_report_free` and pairs allocations from `shapeof_alloc` with `shapeof_dealloc`. The generated C header specifies pointer, length and ownership requirements. Native panics are contained at the boundary. The Wasm build signals a fatal trap.

Successful C calls return UTF-8 JSON containing either schema and notes or the domain failure. JavaScript and Swift decode this internal representation into their public result or exception. The JavaScript package consists of an autonomous ES module and an optimized Wasm binary. `await load(compiledModule)` instantiates the supplied module, checks its version and exposes `version` and synchronous `shape(text, target)`. A lone JS surrogate becomes U+FFFD during UTF-8 encoding. Memory views for the report are created after the call. A trap invalidates the current instance immediately. The next explicit operation instantiates the cached module again.

The release set is built with Xcode 27.2, pinned in `.xcode-version`. Swift links the universal macOS 27 XCFramework for arm64 and x86_64. The local and downloaded framework both undergo the version check before inference. Swift decodes the report into `Inferred` or a typed `ShapeOfError`. SwiftPM verifies the released ZIP against the checksum in the root manifest.

## Verification and distribution

Rust, the packed npm consumer and the Swift consumer use `testdata/cases.json`. Each case specifies the exact result or the public failure and its location. A separate development-only Draft 2020-12 validator checks generated plain schemas with format assertions and checks decimal precision against the original input. Provider profiles have their own expected results.

The release set contains a tested npm tarball, a tested XCFramework ZIP, SHA-256 checksums and a manifest with source commit, sizes and tool versions. Framework headers sit in a directory named after the module so that two XCFrameworks in one app do not collide on `module.modulemap`. ZIP entries carry one fixed UTC time, and pnpm packs a copy so that its lockfile stays out of the package. The Swift consumer test checks out the package into `shapeof.rs`, because a path dependency is identified by its directory name. The version change includes the Swift pin calculated from the actual ZIP. The tag workflow promotes the successful main push artifact for that exact SHA. The immutable release and GitHub Packages distribute the same npm tarball. The owner publishes to npmjs and crates.io. Commands and release recovery are in [AGENTS.md](../AGENTS.md).
