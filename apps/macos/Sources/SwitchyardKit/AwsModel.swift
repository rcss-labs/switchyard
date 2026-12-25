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
    /// The last read failed. What was read before stays.
    public private(set) var unanswered = false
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
        let new = try? await client.awsProfiles()
        guard mine == asked else { return }
        unanswered = new == nil
        if let new { profiles = new }
    }

    /// For snapshots and previews only: shows these profiles without asking Core.
    public func preview(_ new: AwsProfiles, unanswered failed: Bool = false, failure why: AwsFailure? = nil) {
        asked += 1
        profiles = new
        unanswered = failed
        failure = why
    }

    /// Core asks the profiles, and for costs, by what it has stored: the card's unsaved choices are saved first.
    /// false: they could not be saved, and nothing may be asked.
    public func save(_ shown: AwsSettings?) async -> Bool {
        guard let store, let shown, shown != (store.settings.aws ?? AwsSettings()) else { return true }
        var new = store.settings
        new.aws = shown
        return await store.saveSettings(new)
    }

    public func connect(saving shown: AwsSettings? = nil) async {
        guard !connecting, let store else { return }
        connecting = true
        failure = nil
        let request = ConnectorRequest(name: ConnectorService.aws.rawValue, token: nil, site: nil, email: nil, unchecked: false)
        let sending = Task {
            guard await save(shown) else { throw CoreError.rpc(code: -32602, message: store.settingsError ?? AwsWords.unanswered) }
            try Task.checkCancellation()
            return try await store.sendConnect(request)
        }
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

    /// What a failed "Connect" or save said, once its cause is gone.
    public func clearFailure() {
        guard let failure else { return }
        if store?.settingsError == failure.words { store?.settingsError = nil }
        self.failure = nil
    }

    /// What was saved counts on the card until `aws.profiles` answers again.
    func keep(saved new: AwsSettings, over old: AwsSettings) {
        guard let shown = profiles.map({ new.shown($0.profiles, saved: old) }) else { return }
        asked += 1   // an answer asked before the save is older than it
        profiles?.profiles = shown
    }
}
