import Foundation
import Observation

// docs/api.md, "Tunnels": a port of this computer that reaches one through a host, over the owner's own ssh.

public enum TunnelState: String, Codable, Sendable, Equatable {
    case connecting, open, reconnecting, lost, closed
    /// A state from a newer Core: shown as it is, and nothing is opened through it.
    case unknown
    public init(from d: Decoder) throws {
        self = TunnelState(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown
    }
}

public struct Tunnel: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String?
    public var host: String
    public var targetHost: String
    public var targetPort: Int
    public var localPort: Int?
    public var state: TunnelState
    public var since: Date?
    public var tries: Int?
    public var reason: String?

    public init(id: String, name: String? = nil, host: String, targetHost: String, targetPort: Int, localPort: Int? = nil, state: TunnelState) {
        self.id = id; self.name = name; self.host = host; self.targetHost = targetHost
        self.targetPort = targetPort; self.localPort = localPort; self.state = state
    }

    enum CodingKeys: String, CodingKey {
        case id, name, host, targetHost = "target_host", targetPort = "target_port", localPort = "local_port", state, since, tries, reason
    }

    public var title: String { name.flatMap { $0.isEmpty ? nil : CopyText.visible($0) } ?? "\(CopyText.visible(targetHost)):\(targetPort)" }
    public var address: String? { localPort.map { "127.0.0.1:\($0)" } }
    public var route: String {
        "\(address ?? "a free port") -> \(CopyText.visible(targetHost)):\(targetPort) through \(CopyText.visible(host))"
    }

    /// Ports on which a browser has nothing to show.
    private static let notWeb: Set<Int> = [22, 25, 53, 1433, 1521, 2181, 3306, 5432, 5672, 6379, 9042, 9092, 11211, 27017]

    /// What "Open" shows; nil while it is not open, and for a port that serves no pages.
    public var webPage: URL? {
        guard state == .open, let localPort, !Self.notWeb.contains(targetPort) else { return nil }
        return URL(string: "\(targetPort == 443 || targetPort == 8443 ? "https" : "http")://127.0.0.1:\(localPort)")
    }

    public var stateWords: String {
        switch state {
        case .connecting: "connecting"
        case .open: "open"
        // Without a count the host's link is down: nothing is tried until it is back.
        case .reconnecting: tries.map { "reconnecting, try \($0)" } ?? "waits for the connection to \(CopyText.visible(host))"
        case .lost: "lost"
        case .closed: "closed"
        case .unknown: "in a state this app does not know"
        }
    }

    public var facts: String {
        var parts = [stateWords]
        if state == .open, let since { parts.append("since \(since.formatted(date: .abbreviated, time: .shortened))") }
        // On an open tunnel: the last connection the far end did not take.
        if let reason { parts.append(CopyText.visible(reason)) }
        return parts.joined(separator: " · ")
    }

    /// The words that tell an agent where it is.
    public var told: String? {
        address.map { "\(name.flatMap { $0.isEmpty ? nil : CopyText.visible($0) } ?? "\(CopyText.visible(targetHost)):\(targetPort) on \(CopyText.visible(host))") is reachable at \($0)." }
    }
}

public struct Tunnels: Codable, Sendable, Equatable {
    public var open: [Tunnel]
    public var earlier: [Tunnel]
    public var notes: [String]?
    public init(open: [Tunnel] = [], earlier: [Tunnel] = [], notes: [String]? = nil) { self.open = open; self.earlier = earlier; self.notes = notes }
}

public struct TunnelRequest: Equatable, Sendable {
    public var host: String
    public var targetHost: String?
    public var targetPort: Int
    public var localPort: Int?
    public var name: String?

    public init(host: String, targetHost: String? = nil, targetPort: Int, localPort: Int? = nil, name: String? = nil) {
        self.host = host; self.targetHost = targetHost; self.targetPort = targetPort; self.localPort = localPort; self.name = name
    }

    var params: JSONValue {
        var p: [String: JSONValue] = ["host": .string(host), "target_port": .number(Double(targetPort))]
        if let targetHost { p["target_host"] = .string(targetHost) }
        if let localPort { p["local_port"] = .number(Double(localPort)) }
        if let name { p["name"] = .string(name) }
        return .object(p)
    }
}

extension RunningRow {
    /// The tunnel that reaches this server of a host: nil for a row of this computer or without a port.
    public func tunnel(to port: ListeningPort) -> TunnelRequest? {
        guard let host else { return nil }
        let address = port.address
        // A server that listens on one address only is reached there.
        let target = ["0.0.0.0", "::", "*"].contains(address) || address.hasPrefix("127.") ? "127.0.0.1" : address
        // Core takes a name of 100 characters.
        return TunnelRequest(host: host, targetHost: target, targetPort: Int(port.port), name: String(String.UnicodeScalarView(name.unicodeScalars.prefix(100))))
    }
}

extension CoreClient {
    public func tunnels() async throws -> Tunnels { try await call("tunnels.list") }
    public func openTunnel(_ request: TunnelRequest) async throws -> Tunnels { try await call("tunnels.open", params: request.params) }
    public func closeTunnel(_ id: String) async throws -> Tunnels { try await call("tunnels.close", params: ["id": .string(id)]) }
    public func forgetTunnel(_ id: String) async throws -> Tunnels { try await call("tunnels.forget", params: ["id": .string(id)]) }
}

@MainActor @Observable
public final class TunnelsModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var view: Tunnels?
    public private(set) var error: String?
    /// The form for a new one is open.
    public var adding = false
    /// A card is on screen: else a change is not read.
    @ObservationIgnored public private(set) var shown = false
    @ObservationIgnored private var cards: Set<UUID> = []
    @ObservationIgnored public var openPage: @MainActor (URL) -> Void = { _ in }
    /// How long "Open here" waits for its tunnel: a browser that appears much later is a surprise.
    @ObservationIgnored public var patience = Duration.seconds(30)
    @ObservationIgnored public var pause = Duration.seconds(1)
    /// Tunnels whose page is to be shown once they are open.
    private(set) var wanted: Set<String> = []
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0

    /// The computers a tunnel can go through: not this one.
    public var hosts: [AgentHost] { (store?.hosts ?? []).filter { $0.name != localHostName } }

    /// The card changes its place on the screen: the one that leaves says nothing for the one that arrived.
    public func watch(_ card: UUID, _ on: Bool) {
        if on { cards.insert(card) } else { cards.remove(card) }
        shown = !cards.isEmpty
    }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.tunnels(), number) }
        catch { if number > taken { self.error = error.localizedDescription } }
    }

    func changed() async { if shown || !wanted.isEmpty { await load() } }

    private func apply(_ new: Tunnels, _ number: Int) {
        guard number > taken else { return }
        taken = number
        if view != new { view = new }
        error = nil
        settle()
    }

    /// Shows the page of a wanted tunnel that is open now, and gives up one that is lost or gone.
    private func settle() {
        guard let new = view else { return }
        for id in wanted {
            let tunnel = new.open.first { $0.id == id }
            if let tunnel, tunnel.state == .connecting || tunnel.state == .reconnecting { continue }
            wanted.remove(id)
            if let tunnel, tunnel.state == .open { show(tunnel) }
            else if tunnel?.state == .lost { store?.showToast("\(tunnel!.title): the tunnel did not open. \(CopyText.visible(tunnel!.reason ?? ""))", isError: true) }
        }
    }

    /// Its page, or where it is when the port has none.
    private func show(_ tunnel: Tunnel) {
        if let url = tunnel.webPage { openPage(url) }
        else if let address = tunnel.address { store?.showToast("\(address) is open.", isError: false) }
    }

    private func call(_ operation: (CoreClient) async throws -> Tunnels) async throws -> Tunnels? {
        guard supported, let store else { return nil }
        asked += 1
        let number = asked
        let answer = try await operation(store.client)
        apply(answer, number)
        return answer
    }

    /// nil when it was taken, else Core's words.
    public func open(_ request: TunnelRequest) async -> String? {
        do { _ = try await call { try await $0.openTunnel(request) }; return nil }
        catch CoreError.rpc(_, let message) { return message }
        catch { return error.localizedDescription }
    }

    /// One click: a tunnel to the server and its page, once it answers. One that stands already is used.
    public func openHere(_ request: TunnelRequest) async {
        func match(_ t: Tunnel) -> Bool { t.host == request.host && t.targetPort == request.targetPort && t.targetHost == request.targetHost ?? "127.0.0.1" }
        await load()
        var id = view?.open.first { match($0) && $0.state != .lost }?.id
        if let tunnel = view?.open.first(where: { $0.id == id && $0.state == .open }) { return show(tunnel) }
        if id == nil {
            do {
                let answer = try await call { try await $0.openTunnel(request) }
                // A target that has a row already gets no new one.
                id = answer?.open.last { match($0) && $0.state != .lost }?.id
            } catch {
                store?.showToast(error.localizedDescription, isError: true)
                return
            }
        }
        guard let id else { return }
        wanted.insert(id)
        settle()
        let deadline = ContinuousClock.now + patience
        while wanted.contains(id), ContinuousClock.now < deadline {
            try? await Task.sleep(for: pause)
            await load()
        }
        if wanted.remove(id) != nil { store?.showToast("The tunnel is not open yet. It is listed on the Machine screen.", isError: true) }
    }

    public func close(_ id: String) async {
        wanted.remove(id)
        await quietly { try await $0.closeTunnel(id) }
    }

    public func forget(_ id: String) async { await quietly { try await $0.forgetTunnel(id) } }

    /// "Open again": Core replaces a lost row itself, and it stays when this fails.
    public func again(_ tunnel: Tunnel) async {
        let request = TunnelRequest(host: tunnel.host, targetHost: tunnel.targetHost, targetPort: tunnel.targetPort, localPort: tunnel.localPort, name: tunnel.name)
        if let why = await open(request) { store?.showToast(why, isError: true) }
    }

    private func quietly(_ operation: (CoreClient) async throws -> Tunnels) async {
        do { _ = try await call(operation) }
        catch { store?.showToast(error.localizedDescription, isError: true) }
    }

    /// Puts the words into the agent's input; the owner sends them.
    public func tell(_ session: String, about tunnel: Tunnel) async {
        guard let store, let agent = store.session(session), let text = tunnel.told else { return }
        let name = CopyText.visible(store.title(for: agent))
        if let why = await store.paste(text, into: session) { store.showToast("\(name): \(why)", isError: true) }
        else { store.showToast("Put into the input of \(name). Send it there.", isError: false) }
    }
}
