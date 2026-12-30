import Foundation
import Observation

extension CoreClient {
    /// The connections saved in Settings are the list of an owner that is no agent, with calls of their own.
    private func serverCall(_ method: String, of owner: String, _ params: [String: JSONValue]) -> (String, JSONValue) {
        var params = params
        if owner == ServersModel.savedOwner { return ("saved_servers." + method, .object(params)) }
        params["session_id"] = .string(owner)
        return ("servers." + method, .object(params))
    }

    public func servers(of session: String) async throws -> AgentServers {
        let (method, params) = serverCall("list", of: session, [:])
        return try await call(method, params: params)
    }

    public func saveServer(_ server: ServerInput, secret: String?, forgetSecret: Bool, of session: String) async throws -> AgentServers {
        var params: [String: JSONValue] = ["server": server.params]
        if let secret { params["secret"] = .string(secret) }
        if forgetSecret { params["forget_secret"] = .bool(true) }
        let (method, all) = serverCall("save", of: session, params)
        return try await call(method, params: all)
    }

    public func removeServer(_ id: String, of session: String) async throws -> AgentServers {
        let (method, params) = serverCall("remove", of: session, ["id": .string(id)])
        return try await call(method, params: params)
    }

    public func acceptServerKey(_ id: String, fingerprint: String, of session: String) async throws -> AgentServers {
        let (method, params) = serverCall("accept_key", of: session, ["id": .string(id), "fingerprint": .string(fingerprint)])
        return try await call(method, params: params)
    }

    /// Core answers when the try is over, after at most about a minute: on a connection of its own, so that nothing else waits.
    public func tryServer(_ id: String, of session: String) async throws -> AgentServers {
        let (method, params) = serverCall("try", of: session, ["id": .string(id)])
        return try await callAlone(method, params: params, timeout: .seconds(75))
    }

    /// What the app runs to open the desktop of an RDP server.
    public func openServerCommand(_ id: String, of session: String) async throws -> [String] {
        struct Answer: Decodable, Sendable { let argv: [String] }
        let answer: Answer = try await call("servers.open", params: ["session_id": .string(session), "id": .string(id)])
        return answer.argv
    }
}

/// What a save tells the form it came from.
@MainActor private protocol SavingForm: AnyObject {
    var session: String { get }
    var saving: Bool { get set }
    var refusal: String? { get set }
    var refusedField: ServerField? { get set }
}

/// "Add database" or "Edit database".
@MainActor @Observable
public final class DatabaseEditor: Identifiable, SavingForm {
    public nonisolated let id = UUID()
    public let session: String
    public var draft: DatabaseDraft
    /// The text of "How to make a login that can only read" is open.
    public var showsHowto = false
    public fileprivate(set) var saving = false
    public fileprivate(set) var refusal: String?
    public fileprivate(set) var refusedField: ServerField?

    init(session: String, draft: DatabaseDraft) { self.session = session; self.draft = draft }
}

/// The open form, "Add server" or "Edit". What is typed lives only as long as it.
@MainActor @Observable
public final class ServerEditor: Identifiable, SavingForm {
    public nonisolated let id = UUID()
    public let session: String
    public var draft: ServerDraft
    public fileprivate(set) var saving = false
    /// Core's words, and the field they are about.
    public fileprivate(set) var refusal: String?
    public fileprivate(set) var refusedField: ServerField?

    init(session: String, draft: ServerDraft) { self.session = session; self.draft = draft }
}

/// The question before a server is removed or a changed key is accepted.
public struct ServerQuestion {
    public let session: String
    public let question: ConfirmationQuestion
}

/// The panel "Servers" of an agent.
@MainActor @Observable
public final class ServersModel {
    @ObservationIgnored weak var store: AppStore?
    /// Core has the capability `servers`. Without it there is no entry and nothing is asked.
    public internal(set) var supported = false
    /// Core has `saved_servers`: Settings has the page Connections.
    public internal(set) var savedSupported = false
    /// The owner of the saved connections, where an agent's id goes. No agent has it.
    public nonisolated static let savedOwner = "saved"
    private var views: [String: AgentServers] = [:]
    private var errors: [String: String] = [:]
    /// What the last action on a row could not do, by `session/server`.
    private var rowProblems: [String: String] = [:]
    private var trying: Set<String> = []
    /// Rows with a request under way: one at a time.
    private var busy: Set<String> = []
    private var opening: Set<String> = []
    /// The fingerprint a row shows, and the one of them that has been shown long enough to be accepted.
    @ObservationIgnored private var shownKeys: [String: String] = [:]
    private var armedKeys: [String: String] = [:]
    @ObservationIgnored public var keyHold: Duration = .seconds(1)
    @ObservationIgnored public var openHold: Duration = .seconds(3)
    public private(set) var editor: ServerEditor?
    public private(set) var databaseEditor: DatabaseEditor?
    public private(set) var question: ServerQuestion?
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
    public func isOpening(_ id: String, in session: String) -> Bool { opening.contains("\(session)/\(id)") }
    public func isBusy(_ id: String, in session: String) -> Bool { busy.contains("\(session)/\(id)") }
    public func isArmed(_ id: String, fingerprint: String, in session: String) -> Bool { armedKeys["\(session)/\(id)"] == fingerprint }

    public func watch(_ session: String, _ on: Bool) {
        if on { onScreen = session } else if onScreen == session { onScreen = nil }
    }

    public func load(_ session: String) async {
        guard session == Self.savedOwner ? savedSupported : supported, let store else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.servers(of: session), to: session, number) }
        catch { if number > taken[session, default: 0] { errors[session] = Self.words(of: error) } }
    }

    /// Saved connections are also what a routine chooses from: read again once they were read.
    func savedChanged() async {
        if views[Self.savedOwner] != nil || onScreen == Self.savedOwner { await load(Self.savedOwner) }
    }

    func changed(_ session: String) async {
        if session == onScreen { await load(session) }
    }

    func forget(_ session: String) {
        views[session] = nil; errors[session] = nil
        if editor?.session == session || databaseEditor?.session == session { closeEditor() }
    }

    private func apply(_ new: AgentServers, to session: String, _ number: Int) {
        guard number > taken[session, default: 0] else { return }
        taken[session] = number
        var new = new
        // An agent cannot work with a desktop, so none is saved.
        if session == Self.savedOwner { new.protocols.removeAll { $0 == "rdp" } }
        // What a row could not do was said of the server as it was.
        for old in views[session]?.servers ?? [] {
            let now = new.servers.first { $0.id == old.id }
            if now?.state != old.state || now?.hostKey != old.hostKey || now?.problem != old.problem {
                rowProblems["\(session)/\(old.id)"] = nil
            }
        }
        if views[session] != new { views[session] = new }
        errors[session] = nil
    }

    /// Sends a change, which answers with the list. It is numbered at sending, as a read is: one that was overtaken
    /// may be older than what is shown, so the list is read again instead.
    @discardableResult
    private func change(_ session: String, _ send: () async throws -> AgentServers) async throws -> AgentServers {
        asked += 1
        let number = asked
        let answer = try await send()
        if number > taken[session, default: 0] { apply(answer, to: session, number) } else { await load(session) }
        return answer
    }

    /// Core's sentence alone, without what `CoreError` puts before some codes.
    private static func words(of error: Error) -> String {
        if case CoreError.rpc(_, let message) = error { return message }
        return error.localizedDescription
    }

    // MARK: The form

    public func add(to session: String) {
        closeEditor()
        var draft = ServerDraft()
        if let offered = views[session]?.offeredProtocols, !offered.contains(draft.proto), let first = offered.first { draft.setProtocol(first) }
        editor = ServerEditor(session: session, draft: draft)
    }
    public func edit(_ server: AgentServer, of session: String) {
        closeEditor()
        if views[session]?.offeredDatabaseProtocols.contains(server.proto) == true {
            databaseEditor = DatabaseEditor(session: session, draft: DatabaseDraft(server))
        } else {
            editor = ServerEditor(session: session, draft: ServerDraft(server))
        }
    }

    /// Nothing where no database can be used.
    public func addDatabase(to session: String) {
        closeEditor()
        guard let first = views[session]?.offeredDatabaseProtocols.first else { return }
        var draft = DatabaseDraft()
        draft.kind = first
        databaseEditor = DatabaseEditor(session: session, draft: draft)
    }

    public func closeEditor() {
        editor?.draft.secret = ""
        editor = nil
        databaseEditor?.draft.secret = ""
        databaseEditor = nil
    }

    /// "Save and try": saves, closes the form, then tries the connection. A refusal stays in the form.
    public func save(_ editor: ServerEditor) async {
        guard !editor.saving, editor.draft.complete else { return }
        let secret = editor.draft.secretToSend
        await save(editor, editor.draft.input, secret: secret, forget: editor.draft.forgets && secret == nil) {
            editor.draft.secret = ""
            if self.editor === editor { self.editor = nil }
        }
        // This form has no place for a field of a database: the words stand above the buttons.
        if editor.refusedField?.isOfDatabase == true { editor.refusedField = nil }
    }

    public func save(_ editor: DatabaseEditor) async {
        guard !editor.saving, editor.draft.complete else { return }
        let secret = editor.draft.secretToSend
        await save(editor, editor.draft.input(), secret: secret, forget: editor.draft.forgets && secret == nil) {
            editor.draft.secret = ""
            if self.databaseEditor === editor { self.databaseEditor = nil }
        }
    }

    private func save(_ form: some SavingForm, _ input: ServerInput, secret: String?, forget: Bool, close: () -> Void) async {
        guard let store else { return }
        let session = form.session
        form.saving = true
        form.refusal = nil; form.refusedField = nil
        let answer: AgentServers
        do {
            answer = try await change(session) {
                try await store.client.saveServer(input, secret: secret, forgetSecret: forget, of: session)
            }
        } catch {
            form.saving = false
            form.refusal = Self.words(of: error)
            if case CoreError.refused(let field, _) = error { form.refusedField = ServerField(rawValue: field) }
            return
        }
        form.saving = false
        close()
        // A new one has an id only now; names of one agent differ in more than case.
        let saved = answer.servers.first { input.id == nil ? $0.name.lowercased() == input.name.lowercased() : $0.id == input.id }
        guard let saved else { return }
        rowProblems["\(session)/\(saved.id)"] = nil
        if saved.actions(in: answer, finished: false).test { await tryServer(saved.id, of: session) }
    }

    // MARK: A row

    public func tryServer(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store, !busy.contains(key) else { return }
        busy.insert(key); trying.insert(key)
        rowProblems[key] = nil
        defer { busy.remove(key); trying.remove(key) }
        do { try await change(session) { try await store.client.tryServer(id, of: session) } }
        catch { rowProblems[key] = Self.words(of: error) }
    }

    /// The row shows `fingerprint`: "Accept key" is off for a moment, so that a click meant for what was there
    /// before does not accept it.
    public func holdKey(_ id: String, fingerprint: String, of session: String) async {
        let key = "\(session)/\(id)"
        shownKeys[key] = fingerprint
        armedKeys[key] = nil
        do { try await Task.sleep(for: keyHold) } catch { return }
        if shownKeys[key] == fingerprint { armedKeys[key] = fingerprint }
    }

    /// "Accept key" of a row as it is on screen: `server` is what the row was drawn from. A changed key is asked about.
    public func acceptShown(_ server: AgentServer, of session: String) async {
        guard let shown = server.keyToAccept, isArmed(server.id, fingerprint: shown.fingerprint, in: session) else { return }
        let id = server.id, fingerprint = shown.fingerprint
        guard server.keyChanged else { return await accept(id, fingerprint: fingerprint, of: session) }
        let what = shown.keyType == "x509" ? "certificate" : "key"
        let old = server.hostKey.accepted
        let message = """
            \(CopyText.visible(server.name)) no longer shows what you accepted. That is so after it was set up anew, and also when another machine answers in its place.

            Accepted before · \(old?.typeWord ?? "")
            \(old?.fingerprintLines ?? "none")

            Shown now · \(shown.typeWord)
            \(shown.fingerprintLines)
            """
        question = ServerQuestion(session: session, question: ConfirmationQuestion(
            title: "Accept the new \(what)?",
            message: message,
            buttons: [
                // Cancel is first, so that Return accepts nothing.
                ConfirmationButton(title: "Cancel", role: .cancel) {},
                ConfirmationButton(title: "Accept the new \(what)", role: .destructive) { [weak self] in
                    Task { await self?.accept(id, fingerprint: fingerprint, of: session) }
                },
            ]))
    }

    /// `fingerprint` is the one that was on screen: Core takes only that one.
    private func accept(_ id: String, fingerprint: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store, !busy.contains(key) else { return }
        busy.insert(key)
        defer { busy.remove(key) }
        rowProblems[key] = nil
        do { try await change(session) { try await store.client.acceptServerKey(id, fingerprint: fingerprint, of: session) } }
        catch {
            // The server shows another key by now: the list has it.
            await load(session)
            rowProblems[key] = Self.words(of: error)
        }
    }

    public func open(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store, !busy.contains(key) else { return }
        busy.insert(key); opening.insert(key)
        defer { busy.remove(key); opening.remove(key) }
        rowProblems[key] = nil
        do {
            let argv = try await store.client.openServerCommand(id, of: session)
            // It runs as long as the desktop is open: the button waits only until its window is likely there.
            let run = runProgram
            Task { [weak self] in
                if let line = await run(argv) { self?.rowProblems[key] = CopyText.visible(line) }
            }
            try? await Task.sleep(for: openHold)
        } catch { rowProblems[key] = Self.words(of: error) }
    }

    public func askToRemove(_ server: AgentServer, of session: String) {
        var gone = server.hasSecret
            ? "Its \(server.auth == "key_file" ? "passphrase" : "password") is deleted."
            : "The agent can no longer reach it by this name."
        if session == Self.savedOwner {
            if !server.hasSecret { gone = "No routine can use it any more." }
            let used = store?.routines.using(server.id) ?? []
            if !used.isEmpty {
                gone += " Used by the \(used.count == 1 ? "routine" : "routines") \(used.joined(separator: ", ")): the next run needs you."
            }
        }
        let id = server.id
        question = ServerQuestion(session: session, question: ConfirmationQuestion(title: "Remove \(CopyText.visible(server.name))?", message: gone, buttons: [
            ConfirmationButton(title: "Remove", role: .destructive) { [weak self] in Task { await self?.remove(id, of: session) } },
            ConfirmationButton(title: "Cancel", role: .cancel) {},
        ]))
    }

    public func questionEnded() { question = nil }

    public func remove(_ id: String, of session: String) async {
        let key = "\(session)/\(id)"
        guard let store, !busy.contains(key) else { return }
        busy.insert(key)
        defer { busy.remove(key) }
        do { try await change(session) { try await store.client.removeServer(id, of: session) }; rowProblems[key] = nil }
        catch { rowProblems[key] = Self.words(of: error) }
    }
}

/// Starts the program of `servers.open` with its own arguments, without a shell, and keeps the last line it wrote
/// to stderr.
public enum ServerOpener {
    /// nil when it ended with code 0.
    @Sendable public static func run(_ argv: [String]) async -> String? {
        guard let program = argv.first, program.hasPrefix("/") else { return "Switchyard Core did not say what to run." }
        // Not a pipe: writing to one whose reader has quit ends the program, and the desktop with it.
        let path = FileManager.default.temporaryDirectory.appendingPathComponent("switchyard-open-\(UUID().uuidString)").path
        let descriptor = path.withCString { open($0, O_RDWR | O_CREAT | O_EXCL, 0o600) }
        guard descriptor >= 0 else { return "Could not make a temporary file for the RDP program." }
        unlink(path)
        let errors = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        return await withCheckedContinuation { done in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: program)
            process.arguments = Array(argv.dropFirst())
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = FileHandle.nullDevice
            process.standardError = errors
            process.terminationHandler = { ended in
                let code = ended.terminationStatus
                done.resume(returning: code == 0 ? nil : lastLine(of: errors) ?? "The RDP program ended with code \(code).")
            }
            do { try process.run() } catch {
                done.resume(returning: "Could not start \(program): \(error.localizedDescription)")
            }
        }
    }

    private static func lastLine(of file: FileHandle) -> String? {
        guard let end = try? file.seekToEnd(), (try? file.seek(toOffset: end > 4096 ? end - 4096 : 0)) != nil,
              let data = try? file.readToEnd() else { return nil }
        return String(decoding: data, as: UTF8.self).split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }.last { !$0.isEmpty }
    }
}
