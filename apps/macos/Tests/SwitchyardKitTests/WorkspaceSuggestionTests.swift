import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit


private func candidate(_ name: String) -> RepoCandidate { RepoCandidate(path: "/work/\(name)", name: name) }

private func answer(primary: String? = "infra", also: [String] = [], confidence: SuggestionConfidence = .high,
                    reason: String = "The ticket names the infra repository.", problem: String? = nil) -> WorkspaceSuggestion {
    WorkspaceSuggestion(primary: primary.map(candidate), also: also.map(candidate), confidence: confidence,
                        reason: reason, method: problem == nil ? .agent : .none, problem: problem)
}

/// What the fake `ask` was called with, and how it answers.
private final class Asker: @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [(item: String?, text: String?)] = []
    private var plan: [String: (delay: Duration, answer: WorkspaceSuggestion?)] = [:]
    var calls: [(item: String?, text: String?)] { lock.withLock { _calls } }
    func set(_ key: String, delay: Duration = .zero, _ a: WorkspaceSuggestion?) { lock.withLock { plan[key] = (delay, a) } }
    func ask(_ item: String?, _ text: String?, _ agent: AgentKind?) async -> WorkspaceSuggestion? {
        let step = lock.withLock { () -> (delay: Duration, answer: WorkspaceSuggestion?) in
            _calls.append((item, text))
            return plan[item ?? text ?? ""] ?? (.zero, nil)
        }
        if step.delay > .zero { try? await Task.sleep(for: step.delay) }
        return step.answer
    }
}

@MainActor
private final class Filled { var repos: [String] = [] }

@MainActor
private func make(_ asker: Asker, _ filled: Filled, pause: Duration = .milliseconds(40)) -> WorkspaceSuggester {
    WorkspaceSuggester(pause: pause, ask: { await asker.ask($0, $1, $2) }, fill: { filled.repos.append($0.path) })
}

private let longText = "Please add a CloudWatch alarm for NAT gateway port exhaustion in the infra repository"

@MainActor @Suite struct WorkspaceSuggesterTests {
    // MARK: Filling

    @Test func anInboxItemFillsTheFieldAtOnce() async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: .claude)
        #expect(s.isLooking)
        #expect(await waitUntil { !s.isLooking })
        #expect(filled.repos == ["/work/infra"])
        #expect(s.reason == "The ticket names the infra repository.")
        #expect(asker.calls.count == 1 && asker.calls[0].item == "i6")
    }

    @Test func mediumConfidenceFillsToo() async {
        let asker = Asker(); asker.set("i6", answer(confidence: .medium))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        #expect(filled.repos == ["/work/infra"])
        #expect(s.notSureHint == nil)
    }

    @Test(arguments: [SuggestionConfidence.low, .none]) func lowOrNoConfidenceOnlyShowsAHint(_ confidence: SuggestionConfidence) async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools"], confidence: confidence))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        #expect(filled.repos.isEmpty)
        #expect(s.notSureHint == "Not sure which repository this needs. It may be infra or ci-tools.")
    }

    @Test func aProblemIsOneQuietLineAndFillsNothing() async {
        let asker = Asker(); asker.set("i6", answer(primary: nil, confidence: .none, reason: "", problem: "Claude Code did not answer in 25 seconds."))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        #expect(filled.repos.isEmpty)
        #expect(s.problemLine == "Claude Code did not answer in 25 seconds.")
        #expect(s.notSureHint == nil)
    }

    @Test func aCoreWithoutTheMethodGivesNoSuggestionAndNoMessage() async {
        let asker = Asker()   // answers nil, as the store does for "method not found"
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        #expect(filled.repos.isEmpty && s.reason == nil && s.problemLine == nil && s.notSureHint == nil)
    }

    // MARK: Typed text

    @Test func typedTextIsAskedAboutOnlyAfterThePauseAndOnlyOnce() async {
        let asker = Asker(); asker.set(longText, answer())
        let filled = Filled(); let s = make(asker, filled)
        s.textChanged(String(longText.prefix(30)), agent: nil)
        s.textChanged(String(longText.prefix(60)), agent: nil)
        s.textChanged(longText, agent: nil)
        #expect(asker.calls.isEmpty)
        #expect(await waitUntil { filled.repos == ["/work/infra"] })
        #expect(asker.calls.count == 1 && asker.calls[0].text == longText)
    }

    @Test func shortTextIsNeverAsked() async {
        let asker = Asker(); let filled = Filled(); let s = make(asker, filled)
        s.textChanged("fix the alarm", agent: nil)
        try? await Task.sleep(for: .milliseconds(150))
        #expect(asker.calls.isEmpty && !s.isLooking)
    }

    @Test func textThatIsCutShortAgainDropsTheHintsButNotTheField() async {
        let asker = Asker(); asker.set(longText, answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.textChanged(longText, agent: nil)
        #expect(await waitUntil { filled.repos.count == 1 })
        s.textChanged("fix", agent: nil)
        #expect(s.reason == nil && !s.isLooking)
        #expect(filled.repos == ["/work/infra"])
    }

    @Test func anAnswerForAnOlderTextIsDropped() async {
        let older = longText, newer = longText + " and the VPC flow logs"
        let asker = Asker()
        asker.set(older, delay: .milliseconds(300), answer(primary: "old-repo"))
        asker.set(newer, answer(primary: "new-repo"))
        let filled = Filled(); let s = make(asker, filled)
        s.textChanged(older, agent: nil)
        #expect(await waitUntil { asker.calls.count == 1 })
        s.textChanged(newer, agent: nil)
        #expect(await waitUntil { filled.repos == ["/work/new-repo"] })
        try? await Task.sleep(for: .milliseconds(400))
        #expect(filled.repos == ["/work/new-repo"])
        #expect(s.suggestion?.primary?.name == "new-repo")
    }

    // MARK: The owner comes first

    @Test func anAnswerAfterTheOwnerChoseChangesNothing() async {
        let asker = Asker(); asker.set("i6", delay: .milliseconds(150), answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        s.ownerChose()
        try? await Task.sleep(for: .milliseconds(350))
        #expect(filled.repos.isEmpty && s.suggestion == nil && s.reason == nil && !s.isLooking)
    }

    @Test func anAnswerAfterTheWindowClosedChangesNothing() async {
        let asker = Asker(); asker.set("i6", delay: .milliseconds(150), answer())
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        s.close()
        try? await Task.sleep(for: .milliseconds(350))
        #expect(filled.repos.isEmpty && s.suggestion == nil)
    }

    @Test func textTypedAfterTheOwnerChoseIsNeverAskedAbout() async {
        let asker = Asker(); let filled = Filled(); let s = make(asker, filled)
        s.ownerChose()
        s.textChanged(longText, agent: nil)
        try? await Task.sleep(for: .milliseconds(150))
        #expect(asker.calls.isEmpty)
    }

    @Test func createDoesNotWaitForTheSuggestion() async {
        let asker = Asker(); asker.set("i6", delay: .seconds(3), answer())
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(s.isLooking)
        s.close()
        #expect(!s.isLooking && filled.repos.isEmpty)
    }
}

@Suite struct WorkspaceModelTests {
    @Test func suggestionDecodesWithUnknownValuesAndMissingFields() throws {
        let json = #"{"primary":{"path":"/p/infra","name":"infra"},"confidence":"certain","reason":"r","method":"telepathy"}"#
        let s = try CoreJSON.decoder.decode(WorkspaceSuggestion.self, from: Data(json.utf8))
        #expect(s.primary?.name == "infra" && s.also.isEmpty && s.problem == nil)
        #expect(s.confidence == .none && s.method == .none)
        #expect(!s.confidence.fillsTheField)
    }

    @Test func suggestWorkspaceIsOnByDefaultAndKeptWhenSaved() throws {
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8)).suggestWorkspace)
        var s = CoreSettings(); s.suggestWorkspace = false
        let round = try CoreJSON.decoder.decode(CoreSettings.self, from: try CoreJSON.encoder.encode(s))
        #expect(round.suggestWorkspace == false)
        #expect(try JSONValue(encoding: s)["suggest_workspace"] == .bool(false))
    }
}

@Suite struct OtherAgentsTests {
    @Test func otherAgentsOnASessionAreOnePlainLine() {
        #expect(OtherAgentsNote.sessionLine([]) == nil)
        #expect(OtherAgentsNote.sessionLine(["Fix lint"]) == "Another agent works in this folder too: Fix lint")
        #expect(OtherAgentsNote.sessionLine(["A", "B"]) == "Other agents work in this folder too: A, B")
    }

    @Test func aSessionReadsTheOtherAgents() throws {
        let base = #""id":"s","name":"n","agent":"claude","workspace_kind":"scratch","path":"/p","host":"local","state":"running","created_at":"2026-01-01T00:00:00Z""#
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data("{\(base)}".utf8)).otherAgents.isEmpty)
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data("{\(base),\"other_agents\":[\"Fix lint\"]}".utf8)).otherAgents == ["Fix lint"])
    }
}

@MainActor @Suite(.serialized) struct WorkspaceStoreTests {
    private func loaded(_ state: FakeCoreState = .sample()) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
        try server.start()
        let store = makeStore(server: server, viewState: nil)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func aCoreWithoutSuggestGivesNothingAndIsNotAskedAgain() async throws {
        let state = FakeCoreState.sample(); state.suggestEnabled = false
        let (server, store) = try await loaded(state); defer { server.stop(); store.stop() }
        #expect(await store.suggestWorkspace(sourceItemId: "i6", text: nil, agent: nil) == nil)
        #expect(await store.suggestWorkspace(sourceItemId: "i6", text: nil, agent: nil) == nil)
        #expect(server.receivedMethods.filter { $0 == "workspace.suggest" }.count == 1)
        #expect(store.toast == nil)
    }

    @Test func aSuggestionComesBackFromTheFakeCore() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let s = try #require(await store.suggestWorkspace(sourceItemId: "i6", text: nil, agent: .claude))
        #expect(s.confidence == .high && s.primary?.name == "infra" && s.also.count == 2)
    }

    @Test func theSettingIsKeptWhenSettingsAreSaved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var s = store.settings; s.suggestWorkspace = false
        #expect(await store.saveSettings(s))
        #expect(server.state.settings.suggestWorkspace == false)
        #expect(store.settings.suggestWorkspace == false)
    }
}
