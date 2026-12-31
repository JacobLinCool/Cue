// Asks the language model built into macOS to choose one of several options, or
// to write a few versions of a note when there are no options.
// Reads one JSON request from standard input and writes one JSON answer.
import Foundation

#if canImport(FoundationModels)
import FoundationModels

struct Request: Decodable {
    let instructions: String
    let input: String
    let options: [String]?
    let versions: Int?
}

@available(macOS 26.0, *)
func answer(_ request: Request) async throws -> [String: Any] {
    let session = LanguageModelSession(instructions: request.instructions)
    if let options = request.options {
        let root = DynamicGenerationSchema(name: "Choice", anyOf: options)
        let schema = try GenerationSchema(root: root, dependencies: [])
        let reply = try await session.respond(
            to: request.input, schema: schema, options: GenerationOptions(sampling: .greedy))
        return ["choice": try reply.content.value(String.self)]
    }
    let count = request.versions ?? 1
    let list = DynamicGenerationSchema(
        arrayOf: DynamicGenerationSchema(type: String.self),
        minimumElements: count, maximumElements: count)
    // The model reads these names: asked for "versions" it answers "1.0, 1.1".
    let sentences = DynamicGenerationSchema.Property(
        name: "sentences",
        description: "Full sentences that each say what the note may mean", schema: list)
    let root = DynamicGenerationSchema(name: "Sentences", properties: [sentences])
    let schema = try GenerationSchema(root: root, dependencies: [])
    // Without a limit it sometimes repeats itself until its memory is full.
    let options = GenerationOptions(sampling: .greedy, maximumResponseTokens: 220)
    let reply = try await session.respond(to: request.input, schema: schema, options: options)
    return ["versions": try reply.content.value([String].self, forProperty: "sentences")]
}
#endif

func finish(_ reply: [String: Any]) -> Never {
    let data = (try? JSONSerialization.data(withJSONObject: reply)) ?? Data("{}".utf8)
    FileHandle.standardOutput.write(data)
    exit(0)
}

#if canImport(FoundationModels)
if #available(macOS 26.0, *) {
    guard case .available = SystemLanguageModel.default.availability else {
        finish(["available": false])
    }
    if CommandLine.arguments.contains("check") {
        finish(["available": true])
    }
    let data = FileHandle.standardInput.readDataToEndOfFile()
    guard let request = try? JSONDecoder().decode(Request.self, from: data) else {
        finish(["available": true])
    }
    finish((try? await answer(request)) ?? ["available": true])
}
#endif
finish(["available": false])
