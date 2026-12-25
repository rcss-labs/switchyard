import Foundation
import Observation

/// Why the last "Connect" did not connect.
public struct AwsFailure: Equatable, Sendable {
    public var words: String
    public var command: String?
    public init(words: String, command: String? = nil) { self.words = words; self.command = command }
}

/// The AWS card: the profiles as Core lists them, and connecting, which takes no token.
@MainActor @Observable
public final class AwsModel {
    /// Core has the capability `aws_inbox`. Without it there is no card and nothing is asked.
    public internal(set) var supported = false
    /// nil until Core has answered.
    public private(set) var profiles: AwsProfiles?
    public private(set) var connecting = false
    public private(set) var failure: AwsFailure?
    @ObservationIgnored weak var store: AppStore?
    @ObservationIgnored private var client: CoreClient?
    /// Cancelling it closes its connection, and Core saves nothing.
    @ObservationIgnored private var sending: Task<ConnectorStatus, Error>?
    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var asked = 0

    init() {}
    func attach(_ store: AppStore) { self.store = store; client = store.client }

    public func load() async {
        guard supported, let client else { return }
        asked += 1
        let mine = asked
        guard let new = try? await client.awsProfiles(), mine == asked else { return }
        profiles = new
    }

    /// For snapshots and previews only: shows these profiles without asking Core.
    public func preview(_ new: AwsProfiles) {
        asked += 1
        profiles = new
    }

    public func connect() async {
        guard !connecting, let store else { return }
        connecting = true
        failure = nil
        let request = ConnectorRequest(name: ConnectorService.aws.rawValue, token: nil, site: nil, email: nil, unchecked: false)
        let sending = Task { try await store.sendConnect(request) }
        self.sending = sending
        do {
            let entry = try await sending.value
            if !sending.isCancelled { await store.tookConnector(entry) }
        } catch {
            if !sending.isCancelled {
                if case CoreError.refusedCommand(let words, let command) = error { failure = AwsFailure(words: words, command: command) }
                else { failure = AwsFailure(words: error.localizedDescription) }
            }
        }
        connecting = false
        await load()
    }

    public func cancelConnect() { sending?.cancel() }
}
