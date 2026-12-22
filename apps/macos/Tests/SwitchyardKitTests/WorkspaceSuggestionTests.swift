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
        #expect(s.reason == nil && s.alsoOptions.isEmpty && !s.isLooking)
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
        #expect(filled.repos.isEmpty && s.suggestion == nil && s.alsoOptions.isEmpty && s.reason == nil && !s.isLooking)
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

    // MARK: Other repositories

    @Test func otherRepositoriesAreOfferedUntickedAndOnlyTickedOnesAreSent() async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools", "vendor"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        #expect(s.alsoOptions.map(\.name) == ["ci-tools", "vendor"])
        #expect(s.extraFolders(main: "/work/infra", remote: false).isEmpty)
        s.setTicked(candidate("vendor"), true)
        #expect(s.extraFolders(main: "/work/infra", remote: false) == ["/work/vendor"])
        s.setTicked(candidate("vendor"), false)
        #expect(s.extraFolders(main: "/work/infra", remote: false).isEmpty)
    }

    @Test func theMainRepositoryIsNeverAnExtraFolder() async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools", "vendor"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        s.setTicked(candidate("ci-tools"), true)
        s.addFolder("/work/ci-tools")
        s.addFolder("/work/extra")
        // The owner picks ci-tools as the main repository after ticking it as an extra.
        #expect(s.alsoOptions(main: "/work/ci-tools").map(\.name) == ["vendor"])
        #expect(s.extraFolders(main: "/work/ci-tools", remote: false) == ["/work/extra"])
        #expect(s.extraFolders(main: "/work/infra", remote: false) == ["/work/ci-tools", "/work/extra"])
    }

    @Test func extraFoldersAreHiddenAndNotSentForARemoteHost() async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        s.setTicked(candidate("ci-tools"), true)
        s.addFolder("/work/extra")
        #expect(s.extraFolders(main: "/work/infra", remote: true).isEmpty)
        #expect(s.extraFolders(main: nil, remote: false) == ["/work/ci-tools", "/work/extra"])   // a scratch folder may have them
    }

    @Test func createSendsWhatIsOnScreenWithoutWaitingForTheSuggestion() async {
        let asker = Asker(); asker.set("i6", delay: .seconds(3), answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        s.addFolder("/work/mine")
        #expect(s.isLooking)
        // Nothing is awaited: the answer is read as it stands, and a later answer cannot change what was sent.
        #expect(s.extraFolders(main: "/work/infra", remote: false) == ["/work/mine"])
        s.close()
        #expect(!s.isLooking)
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

    @Test func extraFoldersAreSentOnlyWhenThereAreSome() throws {
        var request = CreateSession(workspace: .scratch)
        let plain = try JSONValue(encoding: request)
        #expect(plain["extra_folders"] == nil)
        request.extraFolders = ["/work/ci-tools"]
        #expect(try JSONValue(encoding: request)["extra_folders"] == .array([.string("/work/ci-tools")]))
    }

    @Test func aSessionWithoutExtraFoldersDecodesWithNone() throws {
        let json = #"{"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t","policy":"balanced","state":"running","created_at":"2026-01-01T00:00:00Z"}"#
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8)).extraFolders.isEmpty)
        let with = json.dropLast() + #","extra_folders":["/a","/b"]}"#
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data(with.utf8)).extraFolders == ["/a", "/b"])
    }

    private let base = #""id":"a","session_id":"s","capability":"files_outside_workspace","detail":"Write /w/x/a.txt","requested_at":"2026-01-01T00:00:00Z""#

    @Test func approvalFolderDecodesAndIsAbsentOrBrokenWithoutFailingTheApproval() throws {
        let folder = #""folder":{"path":"/w/x","name":"x","is_repo":true,"dirty":true}"#
        let with = try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base),\(folder)}".utf8))
        #expect(with.folder == ApprovalFolder(path: "/w/x", name: "x", isRepo: true, dirty: true))
        #expect(try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base)}".utf8)).folder == nil)
        #expect(try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base),\"folder\":null}".utf8)).folder == nil)
        #expect(try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base),\"folder\":{\"path\":3}}".utf8)).folder == nil)
    }

    @Test func openFolderIsSentOnlyWhenAsked() throws {
        #expect(try JSONValue(encoding: DecideApproval(id: "a", decision: .once))["open_folder"] == nil)
        #expect(try JSONValue(encoding: DecideApproval(id: "a", decision: .session, openFolder: true))["open_folder"] == .bool(true))
    }

    @Test func suggestWorkspaceIsOnByDefaultAndKeptWhenSaved() throws {
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8)).suggestWorkspace)
        var s = CoreSettings(); s.suggestWorkspace = false
        let round = try CoreJSON.decoder.decode(CoreSettings.self, from: try CoreJSON.encoder.encode(s))
        #expect(round.suggestWorkspace == false)
        #expect(try JSONValue(encoding: s)["suggest_workspace"] == .bool(false))
    }
}

@Suite struct ApprovalChoicesTests {
    private func approval(folder: ApprovalFolder?) -> Approval {
        Approval(id: "a", sessionId: "s", capability: .filesOutsideWorkspace, detail: "Write /w/x/a.txt", folder: folder)
    }

    @Test func withoutAFolderTheCardIsWhatItWasBefore() {
        let c = ApprovalChoices(approval(folder: nil))
        #expect(c.onceTitle == "Allow once" && c.sessionTitle == "Allow for this agent")
        #expect(c.folderTitle == nil && c.opens == nil && c.dirtyNote == nil)
        #expect(c.sessionChoice == ApprovalChoices.Choice(decision: .session, openFolder: false))
        #expect(c.onceChoice == ApprovalChoices.Choice(decision: .once, openFolder: false))
    }

    @Test func withAFolderTheMainButtonOpensItAndOnceMeansOnlyThisFile() {
        let c = ApprovalChoices(approval(folder: ApprovalFolder(path: "/w/x", name: "x", isRepo: true, dirty: false)))
        #expect(c.folderTitle == "Allow x for this session")
        #expect(c.onceTitle == "Only this file")
        #expect(c.folderChoice == ApprovalChoices.Choice(decision: .session, openFolder: true))
        #expect(c.onceChoice == ApprovalChoices.Choice(decision: .once, openFolder: false))
        #expect(c.opens == "Opens /w/x for the rest of this session.")
        #expect(c.dirtyNote == nil)
    }

    @Test func aDirtyFolderSaysSo() {
        let c = ApprovalChoices(approval(folder: ApprovalFolder(path: "/w/x", name: "x", isRepo: true, dirty: true)))
        #expect(c.dirtyNote == "It has uncommitted changes")
    }

    @Test func aLongNameIsShortenedInTheButtonButTheFullPathIsStated() {
        let name = String(repeating: "very-long-repository-name-", count: 5)
        let c = ApprovalChoices(approval(folder: ApprovalFolder(path: "/w/\(name)", name: name, isRepo: false, dirty: false)))
        let title = try! #require(c.folderTitle)
        #expect(title.count < 60 && title.hasPrefix("Allow very-long") && title.hasSuffix("for this session"))
        #expect(c.opens == "Opens /w/\(name) for the rest of this session.")
    }
}

@MainActor @Suite(.serialized) struct WorkspaceStoreTests {
    private func loaded(_ state: FakeCoreState = .sample(gatedCases: true)) async throws -> (FakeCoreServer, AppStore) {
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

    @Test func allowingAFolderForTheSessionOpensItAndOnlyThisFileDoesNot() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let a = try #require(store.approvals.first { $0.isPending && $0.folder != nil })
        let folder = try #require(a.folder)
        let c = ApprovalChoices(a)
        await store.decide(approvalId: a.id, choice: c.folderChoice!)
        #expect(server.state.sessions.first { $0.id == a.sessionId }?.extraFolders.contains(folder.path) == true)
        #expect(await waitUntil { store.session(a.sessionId)?.extraFolders.contains(folder.path) == true })
    }

    @Test func onlyThisFileLeavesTheSessionWithoutExtraFolders() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let a = try #require(store.approvals.first { $0.isPending && $0.folder != nil })
        await store.decide(approvalId: a.id, choice: ApprovalChoices(a).onceChoice)
        #expect(store.approvals.first { $0.id == a.id }?.decision == .once)
        #expect(server.state.sessions.first { $0.id == a.sessionId }?.extraFolders.contains(a.folder!.path) == false)
    }

    @Test func aNotificationStillMeansOnlyThisFile() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let a = try #require(store.approvals.first { $0.isPending && $0.folder != nil })
        #expect(await store.answerFromNotification(sessionId: a.sessionId, decision: .once))
        #expect(server.state.sessions.first { $0.id == a.sessionId }?.extraFolders.contains(a.folder!.path) == false)
    }

    @Test func theSettingIsKeptWhenSettingsAreSaved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var s = store.settings; s.suggestWorkspace = false
        #expect(await store.saveSettings(s))
        #expect(server.state.settings.suggestWorkspace == false)
        #expect(store.settings.suggestWorkspace == false)
    }

    @Test func createSessionCarriesTheExtraFolders() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var request = CreateSession(name: "x", workspace: .scratch)
        request.extraFolders = ["/Users/me/IdeaProjects/ci-tools"]
        let created = try #require(await store.createAgent(request))
        #expect(created.extraFolders == ["/Users/me/IdeaProjects/ci-tools"])
    }
}
