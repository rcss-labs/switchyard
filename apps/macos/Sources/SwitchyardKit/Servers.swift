import Foundation
import Observation

extension CoreClient {
    public func servers(of session: String) async throws -> AgentServers {
        try await call("servers.list", params: ["session_id": .string(session)])
    }

    public func saveServer(_ server: ServerInput, secret: String?, forgetSecret: Bool, of session: String) async throws -> AgentServers {
        var params: [String: JSONValue] = ["session_id": .string(session), "server": server.params]
        if let secret { params["secret"] = .string(secret) }
        if forgetSecret { params["forget_secret"] = .bool(true) }
        return try await call("servers.save", params: .object(params))
    }

    public func removeServer(_ id: String, of session: String) async throws -> AgentServers {
        try await call("servers.remove", params: ["session_id": .string(session), "id": .string(id)])
    }

    public func acceptServerKey(_ id: String, fingerprint: String, of session: String) async throws -> AgentServers {
        try await call("servers.accept_key", params: ["session_id": .string(session), "id": .string(id), "fingerprint": .string(fingerprint)])
    }

    /// Core answers when the try is over, after at most 30 s: on a connection of its own, so that nothing else waits.
    public func tryServer(_ id: String, of session: String) async throws -> AgentServers {
        try await callAlone("servers.try", params: ["session_id": .string(session), "id": .string(id)], timeout: .seconds(45))
    }

    /// What the app runs to open the desktop of an RDP server.
    public func openServerCommand(_ id: String, of session: String) async throws -> [String] {
        struct Answer: Decodable, Sendable { let argv: [String] }
        let answer: Answer = try await call("servers.open", params: ["session_id": .string(session), "id": .string(id)])
        return answer.argv
    }
}

/// The open form, "Add server" or "Edit". What is typed lives only as long as it.
@MainActor @Observable
public final class ServerEditor: Identifiable {
    public nonisolated let id = UUID()
    public let session: String
    public var draft: ServerDraft
    public fileprivate(set) var saving = false
    /// Core's words, and the field they are about.
    public fileprivate(set) var refusal: String?
    public fileprivate(set) var refusedField: ServerField?

    init(session: String, draft: ServerDraft) { self.session = session; self.draft = draft }
}

/// The question before a server is removed.
public struct ServerRemoval {
    public let session: String
    public let question: ConfirmationQuestion
}

/// The panel "Servers" of an agent.
@MainActor @Observable
public final class ServersModel {
    @ObservationIgnored weak var store: AppStore?
    /// Core has the capability `servers`. Without it there is no entry and nothing is asked.
    public internal(set) var supported = false
    private var views: [String: AgentServers] = [:]
    private var errors: [String: String] = [:]
    /// What the last action on a row could not do, by `session/server`.
    private var rowProblems: [String: String] = [:]
    private var trying: Set<String> = []
    public private(set) var editor: ServerEditor?
    public private(set) var removal: ServerRemoval?
    /// Runs what `servers.open` answers; its answer is the line to show, or nil.
    @ObservationIgnored public var runProgram: @Sendable ([String]) async -> String? = ServerOpener.run
    /// The agent whose panel is on screen: else a change is not read.
    @ObservationIgnored private var onScreen: String?
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken: [String: Int] = [:]

    public func of(_ session: String) -> AgentServers? { views[session] }
    public func error(of session: String) -> String? { errors[session] }
    public func problem(of id: String, in session: String) -> String? { rowProblems["\(session)/\(id)"] }
    public func isTrying(_ id: String, in session: String) -> Bool { trying.contains("\(session)/\(id)") }

    public func watch(_ session: String, _ on: Bool) {
        if on { onScreen = session } else if onScreen == session { onScreen = nil }
    }

    public func load(_ session: String) async {
        guard supported, let store else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.servers(of: session), to: session, number) }
        catch { if number > taken[session, default: 0] { errors[session] = Self.words(of: error) } }
    }

    func changed(_ session: String) async {
        if session == onScreen { await load(session) }
    }

    func forget(_ session: String) {
        views[session] = nil; errors[session] = nil
        if editor?.session == session { closeEditor() }
    }

    private func apply(_ new: AgentServers, to session: String, _ number: Int) {
        guard number > taken[session, default: 0] else { return }
        taken[session] = number
        if views[session] != new { views[session] = new }
        errors[session] = nil
    }

    /// An answer to a change holds what Core has at the time it arrives.
    private func take(_ new: AgentServers, of session: String) {
        asked += 1
        apply(new, to: session, asked)
    }

    /// Core's sentence alone, without what `CoreError` puts before some codes.
    private static func words(of error: Error) -> String {
        if case CoreError.rpc(_, let message) = error { return message }
        return error.localizedDescription
    }

    // MARK: The form

    public func add(to session: String) { closeEditor(); editor = ServerEditor(session: session, draft: ServerDraft()) }
    public func edit(_ server: AgentServer, of session: String) { closeEditor(); editor = ServerEditor(session: session, draft: ServerDraft(server)) }

    public func closeEditor() {
        editor?.draft.secret = ""
        editor = nil
    }

    /// "Save and try": saves, closes the form, then tries the connection. A refusal stays in the form.
    public func save(_ editor: ServerEditor) async {
        guard let store, !editor.saving, editor.draft.complete else { return }
        editor.saving = true
        editor.refusal = nil; editor.refusedField = nil
        let input = editor.draft.input, secret = editor.draft.secretToSend
        let answer: AgentServers
        do {
            answer = try await store.client.saveServer(input, secret: secret, forgetSecret: editor.draft.forgets && secret == nil, of: editor.session)
        } catch {
            editor.saving = false
            let words = Self.words(of: error)
            editor.refusal = words
            if case CoreError.refused(let field, _) = error { editor.refusedField = ServerField(rawValue: field) }
            return
        }
        editor.saving = false
        take(answer, of: editor.session)
        editor.draft.secret = ""
        if self.editor === editor { self.editor = nil }
        // A new one has an id only now; names of one agent differ in more than case.
        let saved = answer.servers.first { input.id == nil ? $0.name.lowercased() == input.name.lowercased() : $0.id == input.id }
        guard let saved else { return }
        rowProblems["\(editor.session)/\(saved.id)"] = nil
        if saved.actions(in: answer, finished: false).test { await tryServer(saved.id, of: editor.session) }
    }

    // MARK: A row

    public func tryServer(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store, !trying.contains(key) else { return }
        trying.insert(key)
        rowProblems[key] = nil
        defer { trying.remove(key) }
        do { take(try await store.client.tryServer(id, of: session), of: session) }
        catch { rowProblems[key] = Self.words(of: error) }
    }

    /// `fingerprint` is the one that was on screen: Core takes only that one.
    public func accept(_ id: String, fingerprint: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store else { return }
        rowProblems[key] = nil
        do { take(try await store.client.acceptServerKey(id, fingerprint: fingerprint, of: session), of: session) }
        catch {
            rowProblems[key] = Self.words(of: error)
            // The server shows another key by now: the list has it.
            await load(session)
        }
    }

    public func open(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store else { return }
        rowProblems[key] = nil
        do {
            let argv = try await store.client.openServerCommand(id, of: session)
            // It runs as long as the desktop is open.
            if let line = await runProgram(argv) { rowProblems[key] = CopyText.visible(line) }
        } catch { rowProblems[key] = Self.words(of: error) }
    }

    public func askToRemove(_ server: AgentServer, of session: String) {
        let gone = server.hasSecret
            ? "Its \(server.auth == "key_file" ? "passphrase" : "password") is deleted."
            : "The agent can no longer reach it by this name."
        let id = server.id
        removal = ServerRemoval(session: session, question: ConfirmationQuestion(title: "Remove \(CopyText.visible(server.name))?", message: gone, buttons: [
            ConfirmationButton(title: "Remove", role: .destructive) { [weak self] in Task { await self?.remove(id, of: session) } },
            ConfirmationButton(title: "Cancel", role: .cancel) {},
        ]))
    }

    public func removalEnded() { removal = nil }

    public func remove(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store else { return }
        do { take(try await store.client.removeServer(id, of: session), of: session); rowProblems[key] = nil }
        catch { rowProblems[key] = Self.words(of: error) }
    }
}

/// Starts the program of `servers.open` with its own arguments, without a shell, and keeps the last line it wrote
/// to stderr.
public enum ServerOpener {
    /// nil when it ended with code 0.
    @Sendable public static func run(_ argv: [String]) async -> String? {
        guard let program = argv.first, program.hasPrefix("/") else { return "Switchyard Core did not say what to run." }
        return await withCheckedContinuation { done in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: program)
            process.arguments = Array(argv.dropFirst())
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = FileHandle.nullDevice
            let errors = Pipe()
            process.standardError = errors
            let reader = errors.fileHandleForReading
            let tail = Tail()
            // Read while it runs: a program that fills the pipe stops. Not until the end of the pipe, which a
            // program it left behind can keep open.
            reader.readabilityHandler = { handle in
                let data = handle.availableData
                if data.isEmpty { handle.readabilityHandler = nil; tail.close() } else { tail.add(data) }
            }
            process.terminationHandler = { ended in
                let code = ended.terminationStatus
                Task {
                    for _ in 0..<50 where !tail.closed { try? await Task.sleep(for: .milliseconds(10)) }
                    reader.readabilityHandler = nil
                    done.resume(returning: code == 0 ? nil : tail.lastLine ?? "The RDP program ended with code \(code).")
                }
            }
            do { try process.run() } catch {
                reader.readabilityHandler = nil
                done.resume(returning: "Could not start \(program): \(error.localizedDescription)")
            }
        }
    }

    private final class Tail: @unchecked Sendable {
        private let lock = NSLock()
        private var bytes = Data()
        private var ended = false

        func add(_ data: Data) { lock.withLock { bytes = Data((bytes + data).suffix(4096)) } }
        func close() { lock.withLock { ended = true } }
        var closed: Bool { lock.withLock { ended } }
        var lastLine: String? {
            let text = lock.withLock { String(decoding: bytes, as: UTF8.self) }
            return text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.last { !$0.isEmpty }
        }
    }
}
