import Foundation
import ShapeOfFFI

public enum ShapeOf {
    static let expectedVersion = "0.2.0"
    private static let linkedVersion = shapeof_version().map { String(cString: $0) }

    public static var version: String {
        get throws(ShapeOfError) { try checkedVersion(expectedVersion) }
    }

    static func checkedVersion(_ expected: String) throws(ShapeOfError) -> String {
        guard let linkedVersion, linkedVersion == expected else { throw .version }
        return linkedVersion
    }

    public static func shape(_ examples: String, for target: Target) throws(ShapeOfError) -> Inferred {
        _ = try version
        guard examples.isContiguousUTF8 || examples.utf16.count <= SHAPEOF_MAX_INPUT_UTF16 else { throw .tooLarge }
        var input = examples
        var out = shapeof_report()
        input.withUTF8 { bytes in
            shapeof_infer(bytes.baseAddress, bytes.count, target.rawValue, &out)
        }
        defer { shapeof_report_free(&out) }
        guard out.status == UInt32(SHAPEOF_OK), let data = out.data, out.len > 0 else { throw .internal }
        return try decode(Data(bytes: data, count: out.len))
    }

    static func decode(_ json: Data) throws(ShapeOfError) -> Inferred {
        let report: Report
        do {
            report = try JSONDecoder().decode(Report.self, from: json)
        } catch {
            throw .internal
        }
        switch report {
        case .success(let inferred): return inferred
        case .failure(let error): throw error
        }
    }
}

public enum Target: UInt32, CaseIterable, Sendable {
    case openai = 0
    case anthropic = 1
    case plain = 2
}

public struct Inferred: Decodable, Equatable, Sendable {
    public let schema: String
    public let notes: Notes
}

public struct Notes: Decodable, Equatable, Sendable {
    public let empty: [[String]]
    public let optional: Int
    public let properties: Int
    public let names: Int
    public let rootObject: Bool
    public let schemaDepth: Int
    public let unionNodes: Int
}

public struct SyntaxLocation: Decodable, Equatable, Sendable {
    public let line: Int
    public let column: Int
    public let reason: String
    public let source: String
}

public enum ShapeOfError: Error, Equatable, Sendable {
    case syntax(SyntaxLocation)
    case depth
    case tooLarge
    case tooComplex
    case version
    case `internal`

    public var code: String {
        switch self {
        case .syntax: "syntax"
        case .depth: "depth"
        case .tooLarge: "too_large"
        case .tooComplex: "too_complex"
        case .version: "version"
        case .internal: "internal"
        }
    }
}

private enum Report: Decodable {
    case success(Inferred)
    case failure(ShapeOfError)

    private enum Key: String, CodingKey { case error }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: Key.self)
        guard container.contains(.error) else {
            self = .success(try Inferred(from: decoder))
            return
        }
        if let code = try? container.decode(String.self, forKey: .error) {
            switch code {
            case "depth": self = .failure(.depth)
            case "too_large": self = .failure(.tooLarge)
            case "too_complex": self = .failure(.tooComplex)
            default: self = .failure(.internal)
            }
        } else {
            self = .failure(.syntax(try container.decode(SyntaxLocation.self, forKey: .error)))
        }
    }
}
