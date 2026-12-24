import Foundation
import Observation

// docs/api.md, "Log bundles": an archive that Core unpacks into the agent's folder.

private func grouped(_ n: Int) -> String { n.formatted(.number.locale(Locale(identifier: "en_US"))) }

extension LogBundle {
    /// What goes to an agent as a bundle. A format Core cannot unpack goes too: it is given as it is, and the card says so.
    public static func takes(_ path: String) -> Bool {
        let name = (path as NSString).lastPathComponent.lowercased()
        return [".zip", ".tar", ".tgz", ".gz", ".log", ".7z", ".xz", ".zst", ".bz2"].contains { name.hasSuffix($0) }
    }

    public var stateWords: String {
        switch state {
        case .ready: "ready · \(grouped(files)) \(files == 1 ? "file" : "files") · \(CopyFigures.size(bytes))"
        case .unpacking: done.map { done in "unpacking · \(grouped(done))\(total.map { " of about \(grouped($0))" } ?? "") files" } ?? "unpacking"
        case .counting: "counting errors"
        case .failed: "failed"
        case .cancelled: "cancelled"
        case .givenAsIs: "given to the agent as it is"
        }
    }

    public var countedWords: String? {
        guard let counted, counted.done < counted.total else { return nil }
        return "errors counted in \(grouped(counted.done)) of \(grouped(counted.total)) files"
    }

    public var isBusy: Bool { state == .unpacking || state == .counting }
    var canBeTold: Bool { state == .ready || state == .givenAsIs }
}

extension LeftOut {
    public var words: String {
        let n = grouped(count), one = count == 1
        return switch reason {
        case "leaves_folder": "\(n) \(one ? "entry" : "entries") would leave the folder"
        case "link": "\(n) \(one ? "link" : "links")"
        case "not_a_file": "\(n) \(one ? "is not a file" : "are not files")"
        case "too_deep": "\(n) nested too deep"
        case "over_limit": "\(n) over the limit"
        case "archive_inside": "\(n) \(one ? "archive" : "archives") inside, not unpacked"
        case "unreadable": "\(n) could not be read"
        default: "\(n) left out"
        }
    }
}

@MainActor @Observable public final class BundlesModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    private var lists: [String: [LogBundle]] = [:]
    /// By bundle: why its running agent was not told.
    public private(set) var problems: [String: String] = [:]
    private var untold: Set<String> = []
    /// Added here to a running agent: told once, when it is ready.
    @ObservationIgnored private var toTell: Set<String> = []
    @ObservationIgnored private var stamps: [String: Int] = [:]
    @ObservationIgnored private var adding: Set<String> = []

    func forgetProblems() { if !problems.isEmpty { problems = [:] } }

    private static func key(_ id: String, _ bundle: String) -> String { "\(id)\n\(bundle)" }

    public func list(_ id: String) -> [LogBundle] { lists[id] ?? [] }
    public func canTell(_ id: String, _ bundle: String) -> Bool { untold.contains(Self.key(id, bundle)) }

    /// An event that arrives while a list is read is newer than the list: it is read again.
    public func load(_ id: String) async {
        guard supported, let store else { return }
        for _ in 0..<3 {
            let stamp = stamps[id, default: 0]
            guard let new = try? await store.client.bundles(id) else { return }
            if stamp == stamps[id, default: 0] { lists[id] = new; return }
        }
    }

    public func take(_ id: String, _ bundle: LogBundle) {
        stamps[id, default: 0] += 1
        if let i = lists[id]?.firstIndex(where: { $0.id == bundle.id }) { lists[id]?[i] = bundle } else { lists[id, default: []].append(bundle) }
        follow(id, bundle)
    }

    /// The answer to the call that made it: an event may have been quicker.
    private func made(_ id: String, _ bundle: LogBundle) {
        toTell.insert(Self.key(id, bundle.id))
        if let now = lists[id]?.first(where: { $0.id == bundle.id }) { follow(id, now) } else { take(id, bundle) }
        if store?.onScreenAgent == id { store?.open(agent: id, panel: .bundles) }
    }

    private func follow(_ id: String, _ bundle: LogBundle) {
        let key = Self.key(id, bundle.id)
        guard toTell.contains(key) else { return }
        if bundle.canBeTold { toTell.remove(key); Task { await tell(id, bundle.id) } }
        else if !bundle.isBusy { toTell.remove(key) }
    }

    public func add(_ paths: [String], to id: String) async {
        guard supported, let store else { return }
        for path in paths {
            let key = Self.key(id, path)
            guard adding.insert(key).inserted else { continue }
            defer { adding.remove(key) }
            do { made(id, try await store.client.addBundle(id, path: path)) }
            catch CoreError.rpc(_, let message) { store.showToast(message, isError: true) }
            catch { store.showToast(error.localizedDescription, isError: true) }
        }
    }

    public func addFromTicket(_ item: String, attachment: String, to id: String) async {
        guard supported, let store else { return }
        let key = Self.key(id, attachment)
        guard adding.insert(key).inserted else { return }
        defer { adding.remove(key) }
        do {
            made(id, try await store.client.bundleFromTicket(id, item: item, attachment: attachment))
            store.open(agent: id, panel: .bundles)
        } catch CoreError.rpc(_, let message) { store.showToast(message, isError: true) }
        catch { store.showToast(error.localizedDescription, isError: true) }
    }

    public func isAdding(_ id: String, _ attachment: String) -> Bool { adding.contains(Self.key(id, attachment)) }

    public func tell(_ id: String, _ bundle: String) async {
        guard let store else { return }
        let key = Self.key(id, bundle)
        // Taken away first: a second click, or a second event, sends nothing.
        untold.remove(key)
        problems[bundle] = nil
        do {
            var why: String?
            if store.questions.terminal?(id)?.canType != true { why = "This agent's terminal is not open here." }
            else { why = await store.paste(try await store.client.bundleTold(id, id: bundle), into: id) }
            if let why { untold.insert(key); problems[bundle] = "The agent was not told. \(why)" }
        } catch {
            untold.insert(key)
            problems[bundle] = "The agent was not told. \(error.localizedDescription)"
        }
    }

    public func cancel(_ id: String, _ bundle: String) async { await drop(id, bundle) { try await $0.cancelBundle(id, id: bundle) } }
    public func remove(_ id: String, _ bundle: String) async { await drop(id, bundle) { try await $0.removeBundle(id, id: bundle) } }

    private func drop(_ id: String, _ bundle: String, _ call: (CoreClient) async throws -> [LogBundle]) async {
        guard let store else { return }
        do {
            lists[id] = try await call(store.client)
            stamps[id, default: 0] += 1
            toTell.remove(Self.key(id, bundle))
            untold.remove(Self.key(id, bundle))
            problems[bundle] = nil
        } catch {
            store.showToast(error.localizedDescription, isError: true)
        }
    }
}
