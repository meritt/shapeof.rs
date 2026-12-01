import Foundation
import Testing

@testable import ShapeOf

private struct Want: Decodable {
    let schema: String?
    let notes: Notes?
    let code: String?
    let at: SyntaxLocation?
}

private struct Case: Decodable {
    let name: String
    let target: String
    let input: String
    let want: Want
}

private struct Corpus: Decodable {
    let format: Int
    let cases: [Case]
}

private let corpusURL: URL = {
    if let path = ProcessInfo.processInfo.environment["SHAPEOF_CORPUS"] {
        return URL(fileURLWithPath: path)
    }
    return URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .appendingPathComponent("../../../../testdata/cases.json")
        .standardized
}()

@Test func corpusCases() throws {
    let corpus = try JSONDecoder().decode(Corpus.self, from: Data(contentsOf: corpusURL))
    #expect(corpus.format == 2)
    #expect(!corpus.cases.isEmpty)
    for c in corpus.cases {
        let target = try #require(Target.allCases.first { "\($0)" == c.target }, "\(c.name)")
        do {
            let inferred = try ShapeOf.shape(c.input, for: target)
            #expect(c.want.code == nil, "\(c.name)")
            #expect(inferred.schema == c.want.schema, "\(c.name)")
            #expect(inferred.notes == c.want.notes, "\(c.name)")
            let fields = Set(Mirror(reflecting: inferred.notes).children.compactMap(\.label))
            #expect(fields == ["empty", "optional", "properties", "names", "rootObject", "schemaDepth", "unionNodes"])
        } catch {
            #expect(error.code == c.want.code, "\(c.name)")
            if case .syntax(let at) = error {
                #expect(at == c.want.at, "\(c.name)")
            } else {
                #expect(c.want.at == nil, "\(c.name)")
            }
        }
    }
}

@Test func verifiesTheLinkedLibraryVersion() throws {
    #expect(try ShapeOf.version == ShapeOf.expectedVersion)
    #expect(throws: ShapeOfError.version) { try ShapeOf.checkedVersion("0.0.0-mismatched") }
}

@Test func handlesAllWireFailures() {
    let failures: [(String, ShapeOfError)] = [
        (#"{"error":"depth"}"#, .depth),
        (#"{"error":"too_large"}"#, .tooLarge),
        (#"{"error":"too_complex"}"#, .tooComplex),
        (#"{"error":"unknown"}"#, .internal),
        (#"{"error":{"line":1}}"#, .internal),
        (#"{"notes":{}}"#, .internal),
    ]
    for (wire, failure) in failures {
        #expect(throws: failure) { try ShapeOf.decode(Data(wire.utf8)) }
    }
}

@Test func processesNewInputAfterRefusal() throws {
    var units = Array(("\"" + String(repeating: "😀", count: 499_999) + "\"").utf16)
    let atLimit = NSString(characters: units, length: units.count) as String
    #expect(try ShapeOf.shape(atLimit, for: .plain).notes.schemaDepth == 0)
    units.append(0x20)
    let overLimit = NSString(characters: units, length: units.count) as String
    #expect(throws: ShapeOfError.tooLarge) { try ShapeOf.shape(overLimit, for: .plain) }
    let scalar = try ShapeOf.shape("42", for: .plain)
    #expect(scalar.notes.schemaDepth == 0)
}
