import Foundation
import Observation

// docs/api.md, "Left running": the servers and containers agents left behind.

public struct RunningAddress: Equatable, Sendable {
    /// nil for a host's row: it cannot be opened from here.
    public var open: URL?
    public var copy: String
}

extension RunningRow {
    public func owner(_ name: (String) -> String?, ended: (String) -> Date? = { _ in nil }) -> String {
        guard let sessionId else { return "no agent is known" }
        guard let known = name(sessionId) ?? sessionName else {
            return "an agent that was removed" + (endedAt.map { ", ended on \($0.formatted(.dateTime.day().month(.abbreviated)))" } ?? "")
        }
        let who = CopyText.visible(known)
        let over = sessionState == .done || sessionState == .failed
        if let date = endedAt ?? (over ? ended(sessionId) : nil) { return "\(who), ended on \(date.formatted(.dateTime.day().month(.abbreviated)))" }
        if by == "folder" { return "stands in the folder of \(who)" }
        return sessionState.map { "\(who) · \($0 == .waitingOnMe ? "Waiting for you" : $0.title)" } ?? who
    }

    public var belowWords: String? {
        guard let below, below > 0 else { return nil }
        return below == 1 ? "1 process below it will go on" : "\(below) processes below it will go on"
    }

    private static func bracketed(_ address: String) -> String { address.contains(":") ? "[\(address)]" : address }
    private static func isEveryAddress(_ address: String) -> Bool { ["0.0.0.0", "::", "*"].contains(address) }

    public var portWords: [String] {
        ports.map { port in
            let place = Self.isEveryAddress(port.address) ? "all addresses, port \(port.port)" : "\(Self.bracketed(CopyText.visible(port.address))):\(port.port)"
            return port.openToNetwork ? "\(place): reachable from the network" : place
        }
    }

    /// One for each port, at the address it really listens on.
    public var addresses: [RunningAddress] {
        ports.map { port in
            if let host { return RunningAddress(open: nil, copy: "\(CopyText.visible(host)):\(port.port)") }
            let local = Self.isEveryAddress(port.address) || port.address == "::1" || port.address == "127.0.0.1"
            let name = local ? "localhost" : Self.bracketed(port.address)
            return RunningAddress(open: URL(string: "http://\(name):\(port.port)"), copy: "\(name):\(port.port)")
        }
    }
}

@MainActor @Observable public final class RunningModel {
    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var view: Running?
    @ObservationIgnored private var watching = false
    public private(set) var error: String?
    /// Rows that Core said had ended already, until a list no longer has them.
    public private(set) var ended: Set<String> = []
    public private(set) var problems: [String: String] = [:]
    public private(set) var stopping: Set<String> = []
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var taken = 0
    /// After a stop, the list is read again when "Stop by force" can be offered.
    @ObservationIgnored var forceAfter: Duration = .milliseconds(5500)

    /// The rows as they stand while the pointer is over the card.
    private var held: [RunningRow]?
    public var shownRows: [RunningRow] { held ?? view?.rows ?? [] }
    /// Ended, or no longer listed while its place is still held.
    public func isOver(_ id: String) -> Bool { ended.contains(id) || view?.rows.contains { $0.id == id } != true }
    /// No row moves under the pointer: new ones come at the end, and the order is settled when it has left.
    public func hold(_ on: Bool) { held = on ? held ?? view?.rows : nil }

    /// The card is shown: only then is it read again for an event.
    public func watch(_ on: Bool) { watching = on }
    func changed() { if watching { Task { await load() } } }

    public func load() async {
        guard supported, let store else { return }
        asked += 1
        let number = asked
        do { apply(try await store.client.running(), number) }
        catch { if number > taken { self.error = error.localizedDescription } }
    }

    private func apply(_ new: Running, _ number: Int) {
        guard number > taken else { return }
        taken = number
        view = new
        error = nil
        let there = Set(new.rows.map(\.id))
        if let rows = held {
            let known = Set(rows.map(\.id))
            held = rows.map { row in new.rows.first { $0.id == row.id } ?? row } + new.rows.filter { !known.contains($0.id) }
        }
        ended.formIntersection(there)
        problems = problems.filter { there.contains($0.key) }
    }

    /// Why "Stop" did not work stays until its row goes or it is pressed again.
    func forgetError() { error = nil }

    /// Ends that row and nothing else, at once.
    public func stop(_ row: RunningRow, force: Bool = false) async {
        guard supported, let store, stopping.insert(row.id).inserted else { return }
        defer { stopping.remove(row.id) }
        problems[row.id] = nil
        asked += 1
        let number = asked
        do {
            apply(try await store.client.stopRunning(row.id, force: force), number)
            if !force, view?.rows.contains(where: { $0.id == row.id }) == true {
                Task { [weak self, forceAfter] in try? await Task.sleep(for: forceAfter); await self?.load() }
            }
        } catch CoreError.rpc(let code, let message) {
            problems[row.id] = message
            if code == CoreError.notFoundCode { ended.insert(row.id) }
        } catch {
            problems[row.id] = error.localizedDescription
        }
    }
}
