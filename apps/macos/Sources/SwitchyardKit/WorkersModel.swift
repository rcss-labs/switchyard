import CoreGraphics
import Foundation
import Observation

/// One agent, subagent or background command, as `sessions.workers` reports it.
public struct Worker: Codable, Sendable, Equatable, Identifiable {
    public enum Kind: String, Codable, Sendable { case main, subagent, command }
    public enum State: String, Codable, Sendable { case running, waiting, done, failed, stopped }

    public var id: String
    public var parent: String?
    public var kind: Kind
    public var title: String
    public var role: String?
    public var model: String?
    public var state: State
    public var startedAt: Date?
    public var endedAt: Date?
    public var activity: String?

    enum CodingKeys: String, CodingKey {
        case id, parent, kind, title, role, model, state, activity
        case startedAt = "started_at", endedAt = "ended_at"
    }

    public init(id: String, parent: String? = "main", kind: Kind = .subagent, title: String, role: String? = nil, model: String? = nil,
                state: State, startedAt: Date? = nil, endedAt: Date? = nil, activity: String? = nil) {
        self.id = id; self.parent = parent; self.kind = kind; self.title = title; self.role = role; self.model = model
        self.state = state; self.startedAt = startedAt; self.endedAt = endedAt; self.activity = activity
    }
}

public struct WorkersAnswer: Codable, Sendable, Equatable {
    public var supported: Bool
    public var workers: [Worker]
    public init(supported: Bool, workers: [Worker]) { self.supported = supported; self.workers = workers }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        supported = try c.decode(Bool.self, forKey: .supported)
        // A worker of a kind or state this version does not know is left out, not the whole picture.
        workers = try c.decodeIfPresent([Lossy<Worker>].self, forKey: .workers)?.compactMap(\.value) ?? []
    }
}

public struct WorkerStep: Codable, Sendable, Equatable {
    public var at: Date?
    public var text: String
    public init(at: Date?, text: String) { self.at = at; self.text = text }
}

/// What `sessions.worker` tells about one box: its full task and its latest steps, oldest first.
public struct WorkerDetail: Codable, Sendable, Equatable {
    public var task: String?
    public var steps: [WorkerStep]
    public init(task: String?, steps: [WorkerStep]) { self.task = task; self.steps = steps }
}

extension CoreClient {
    public func workers(_ id: String) async throws -> WorkersAnswer { try await call("sessions.workers", params: .object(["id": .string(id)])) }
    public func worker(_ id: String, worker: String) async throws -> WorkerDetail {
        try await call("sessions.worker", params: .object(["id": .string(id), "worker": .string(worker)]))
    }
}

/// What the Workers panel shows. It asks Core only while `watch` runs, which is as long as the panel is open.
@MainActor @Observable
public final class WorkersModel {
    public enum Phase: Equatable, Sendable {
        case loading, loaded
        /// Core could not read the CLI's logs.
        case unsupported
        /// A Core that does not know `sessions.workers`.
        case coreTooOld
        case failed(String)
    }

    public private(set) var agent: String?
    public private(set) var phase = Phase.loading
    public private(set) var workers: [Worker] = []
    /// Made only when the workers change.
    public private(set) var layout = WorkersLayout([])
    @ObservationIgnored private(set) var layoutsMade = 0
    /// The box whose details are open.
    public private(set) var selected: String?
    public private(set) var detail: WorkerDetail?
    @ObservationIgnored var interval: Duration = .seconds(2)
    @ObservationIgnored private let client: CoreClient
    /// Counts the calls of `watch`: only the latest one may change what is shown.
    @ObservationIgnored private var generation = 0

    public init(client: CoreClient) { self.client = client }

    /// Asks Core about one agent every two seconds, until the task is cancelled or another agent is watched.
    public func watch(_ agent: String) async {
        generation += 1
        let mine = generation
        if agent != self.agent {
            self.agent = agent
            phase = .loading
            workers = []
            layout = WorkersLayout([])
            select(nil)
        }
        var current: Bool { mine == generation && !Task.isCancelled }
        while current {
            do {
                let answer = try await client.workers(agent)
                guard current else { break }
                // The same answer again changes nothing, so nothing is laid out or drawn again.
                show(answer.supported ? .loaded : .unsupported)
                if workers != answer.workers {
                    workers = answer.workers
                    layout = WorkersLayout(answer.workers)
                    layoutsMade += 1
                }
                await loadDetail()
            } catch let error as CoreError where error.isMethodNotFound {
                if current { show(.coreTooOld) }
                break
            } catch {
                // The picture there is stays; without one, say why.
                if current, workers.isEmpty { show(.failed(error.localizedDescription)) }
            }
            try? await Task.sleep(for: interval)
        }
    }

    private func show(_ next: Phase) {
        if phase != next { phase = next }
    }

    /// Opens the details of a box, or closes them.
    public func select(_ worker: String?) {
        guard worker != selected else { return }
        selected = worker
        detail = nil
        if worker != nil { Task { await loadDetail() } }
    }

    private func loadDetail() async {
        guard let agent, let selected else { return }
        guard let answer = try? await client.worker(agent, worker: selected) else { return }
        if self.agent == agent, self.selected == selected, detail != answer { detail = answer }
    }
}
