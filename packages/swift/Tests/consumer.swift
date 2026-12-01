import ShapeOf

let version = try ShapeOf.version
precondition(!version.isEmpty)
let inferred = try ShapeOf.shape(#"{"id": 1}"#, for: .openai)
precondition(inferred.notes.rootObject && inferred.notes.schemaDepth == 1 && inferred.notes.unionNodes == 0)
do {
    _ = try ShapeOf.shape("[", for: .plain)
    preconditionFailure("malformed input succeeded")
} catch ShapeOfError.syntax(let at) {
    precondition(at.line == 1 && at.column >= 1)
}
