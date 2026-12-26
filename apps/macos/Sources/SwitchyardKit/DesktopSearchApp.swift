import Foundation
import Observation

// What the app does with the desktop's search, without drawing: which run feeds the index, the two
// switches, what a place opens and the text a link brings into the New agent form.

/// Feeds the keeper from the store: once after the first full list, then on every change of the agents,
/// the Inbox and the settings. One task reads the store and waits for each write, so that they arrive in order.
@MainActor public final class SearchIndexFeed {
    private var task: Task<Void, Never>?

    /// Only the built app, on the owner's own Core: tests, scenarios, snapshots and `make run-fake` show
    /// made-up agents, which must not reach the owner's search.
    public static func mayIndex(environment: [String: String], bundleId: String?) -> Bool {
        let ownRun = ["SWITCHYARD_SOCKET", "SWITCHYARD_SNAPSHOT_DIR", "SWITCHYARD_DEFAULTS_SUITE"]
        return bundleId == "com.rcsslabs.switchyard" && ownRun.allSatisfy { (environment[$0] ?? "").isEmpty }
    }

    public init(store: AppStore, keeper: SearchIndexKeeper) {
        let (changes, changed) = AsyncStream<Void>.makeStream(bufferingPolicy: .bufferingNewest(1))
        changed.yield()
        task = Task { [weak store] in
            for await _ in changes {
                guard let store else { return }
                let now: (sessions: [Session], items: [SourceItem], settings: LauncherSettings)? = withObservationTracking {
                    // A Core that is known to lack the search has no switch to turn it off: nothing stays.
                    if store.instrumentsKnown && !store.launcherSupported {
                        return ([], [], LauncherSettings(agents: false, inbox: false))
                    }
                    // Not before the lists are loaded: an empty list would empty the whole index.
                    guard store.launcherSupported, store.listsLoaded else { return nil }
                    return (store.sessions, store.inbox, store.settings.launcher)
                } onChange: {
                    changed.yield()
                }
                if let now { await keeper.follow(sessions: now.sessions, items: now.items, settings: now.settings) }
            }
        }
    }

    public func stop() {
        task?.cancel()
        task = nil
    }
}

/// Waits for a completion handler, at most `limit`: a service that never answers counts as a failure.
public func answered(within limit: Duration, _ start: @Sendable (@escaping @Sendable ((any Error)?) -> Void) -> Void) async throws {
    try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
        let once = OnceFlag()
        let end: @Sendable ((any Error)?) -> Void = { error in
            guard once.take() else { return }
            if let error { continuation.resume(throwing: error) } else { continuation.resume() }
        }
        start(end)
        Task {
            try? await Task.sleep(for: limit)
            end(IndexFailure())
        }
    }
}

extension AppStore {
    /// "Find agents from the desktop's search". Off shows off only after every item is deleted.
    public func setSearchNames(_ on: Bool) async {
        await saveSearch(LauncherSettings(agents: on, inbox: settings.launcher.inbox))
    }

    /// "Also Inbox items".
    public func setSearchItems(_ on: Bool) async {
        await saveSearch(LauncherSettings(agents: settings.launcher.agents, inbox: on))
    }

    private func saveSearch(_ new: LauncherSettings) async {
        guard !launcherSaving else { return }
        launcherSaving = true
        defer { launcherSaving = false }
        launcherProblem = nil
        let switchingOff = settings.launcher.agents && !new.agents
        let switchingOn = !settings.launcher.agents && new.agents
        if switchingOff, let searchKeeper, case .failure(let failure) = await searchKeeper.turnOff() {
            launcherProblem = failure.message
            return
        }
        let saved = await send(["launcher": .object(["agents": .bool(new.agents), "inbox": .bool(new.inbox)])])
        if !saved {
            launcherProblem = settingsError ?? "The settings could not be saved."
            settingsError = nil
        }
        // Off that was not saved, or on that was: the keeper must not stay off.
        if (switchingOff && !saved) || (switchingOn && saved) { await searchKeeper?.turnOn() }
        // The Inbox titles alone: the switch is saved, so what the index still holds has to be said.
        if saved && new.agents && !new.inbox && !switchingOn, let searchKeeper,
           !(await searchKeeper.follow(sessions: sessions, items: inbox, settings: new)) {
            launcherProblem = IndexFailure().message
        }
    }
}

/// Opens the place that Spotlight or an address asks for. Opening starts, answers, saves and sends nothing.
@MainActor public final class PlaceOpener {
    public nonisolated static let defaultLimit = Duration.seconds(60)
    private let store: AppStore
    private let writer: (any SearchIndexWriting)?
    private let limit: Duration
    /// Numbers the places: the last one wins.
    private var asked = 0

    public init(store: AppStore, writer: (any SearchIndexWriting)?, limit: Duration = PlaceOpener.defaultLimit) {
        self.store = store
        self.writer = writer
        self.limit = limit
    }

    public func open(_ place: OpenPlace) {
        asked += 1
        let mine = asked
        store.onShowMainWindow?()
        guard place != .show else { return }
        if isReady { return apply(place) }
        // The app may just have been started: it waits for Core and the lists, but not for ever.
        let deadline = ContinuousClock.now + limit
        Task { [weak self] in
            while true {
                try? await Task.sleep(for: .milliseconds(100))
                guard let self, self.asked == mine else { return }
                guard ContinuousClock.now < deadline else {
                    return self.store.showToast("Switchyard could not open that place in time.", isError: true)
                }
                if self.isReady { return self.apply(place) }
            }
        }
    }

    private var isReady: Bool { store.hasLoaded && store.listsLoaded }

    private func apply(_ place: OpenPlace) {
        store.jumpShown = false
        // The start and "Send to agent" sheets hang on the screen that is shown: another one would take their
        // draft with it. The New agent form replaces nothing.
        if case .new = place {} else if store.hasTypedSheet {
            store.showToast("Close the open form first.", isError: true)
            store.onShowMainWindow?()
            return
        }
        switch place {
        case .agent(let id), .ask(let id):
            guard let session = store.session(id) else { return gone(place) }
            store.placeKeys.placed()
            // An agent that waits now is as good as asked for by its question, whichever way it is named.
            var asks = session.state == .waitingOnMe
            if case .ask = place { asks = true }
            store.openFromNotice(kind: asks ? .waitingOnYou : .agentFinished, sessionId: id)
            // A program or a link opened it, not a click: like a question the dropdown moved on to, it takes
            // nothing for half a second and nothing that was already pressed.
            if asks, let ask = store.ask(for: id) { store.questions.moved(id, to: ask.key) }
        case .item(let id):
            // Only the Inbox, also from a web page: selecting an item here reads it, marks it seen and has
            // it checked by an AI.
            store.route = .inbox
            if store.sourceItem(id) == nil { forget(place) }
            store.onShowMainWindow?()
        case .new(let text):
            // Also an empty one: a form that a link opened does not start on a stray Return.
            store.newAgentLinkText = text
            store.showNewAgent = true
            store.onShowMainWindow?()
        case .questions:
            store.route = .questions
            store.onShowMainWindow?()
        case .show:
            break
        }
    }

    private func gone(_ place: OpenPlace) {
        store.showToast("That agent is not there any more.", isError: true)
        store.onShowMainWindow?()
        forget(place)
    }

    private func forget(_ place: OpenPlace) {
        guard let writer else { return }
        // An agent's item is under `agent:`, however it was asked for.
        let id = if case .ask(let agent) = place { OpenPlace.agent(agent).place } else { place.place }
        Task { try? await writer.delete(ids: [id]) }
    }
}

/// The New agent form's text when a link brought it. Until the owner edits it, it goes to no program and no
/// AI: no repository is suggested for it, and Return does not start the agent.
public struct LinkedPrompt: Equatable {
    private var given: String?
    /// The line "Filled in from a link" stays while the form is open, also after an edit.
    public private(set) var fromLink = false
    /// A link's text was not taken: there was a draft.
    public private(set) var refused = false

    public init() {}

    /// The text is still as the link brought it.
    public var isAsGiven: Bool { given != nil }

    /// `hidden`: a template's blanks stand where the field is.
    public mutating func take(_ text: String, into prompt: inout String, hidden: Bool) {
        let empty = prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        guard !hidden, empty || prompt == text else {
            // A link without a text had nothing to bring.
            refused = !text.isEmpty
            return
        }
        refused = false
        given = text
        fromLink = !text.isEmpty
        prompt = text
    }

    /// Call when the text changes: whether it may be sent for a suggestion. White space, wherever it is, is no
    /// edit: a stray Return or space must not send a link's text.
    public mutating func mayAsk(_ prompt: String) -> Bool {
        let bare = { (text: String) in text.filter { !$0.isWhitespace } }
        if let given, bare(prompt) == bare(given) { return false }
        given = nil
        return true
    }
}
