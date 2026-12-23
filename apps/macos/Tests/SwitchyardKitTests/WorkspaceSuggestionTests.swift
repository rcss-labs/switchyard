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
        #expect(s.extraFolders(main: "/work/infra").isEmpty)
        s.setTicked(candidate("vendor"), true)
        #expect(s.extraFolders(main: "/work/infra") == ["/work/vendor"])
        s.setTicked(candidate("vendor"), false)
        #expect(s.extraFolders(main: "/work/infra").isEmpty)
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
        #expect(s.extraFolders(main: "/work/ci-tools") == ["/work/extra"])
        #expect(s.extraFolders(main: "/work/infra") == ["/work/ci-tools", "/work/extra"])
    }

    @Test func aRemoteHostGetsOnlyTheFoldersTypedForItAndThisComputerKeepsItsOwn() async {
        let asker = Asker(); asker.set("i6", answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        #expect(await waitUntil { !s.isLooking })
        s.setTicked(candidate("ci-tools"), true)
        s.addFolder("/work/extra")
        #expect(WorkspaceSuggester.canNameFolders(on: "build-box"))
        // Nothing chosen for this computer goes to the other one, and no local suggestion is ticked for a remote one.
        #expect(s.extraFolders(main: "/work/infra", host: "build-box").isEmpty)
        s.setTypedFolder("~/second", on: "build-box")
        s.addFolder("/srv/third", on: "build-box")
        #expect(s.extraFolders(main: nil, host: "build-box") == ["/srv/third", "~/second"])
        #expect(s.extraFolders(main: nil) == ["/work/ci-tools", "/work/extra"])
        #expect(s.extraFolders(main: nil, host: "other-box").isEmpty)
    }

    @Test func createSendsWhatIsOnScreenWithoutWaitingForTheSuggestion() async {
        let asker = Asker(); asker.set("i6", delay: .seconds(3), answer(also: ["ci-tools"]))
        let filled = Filled(); let s = make(asker, filled)
        s.askForItem("i6", agent: nil)
        s.addFolder("/work/mine")
        #expect(s.isLooking)
        // Nothing is awaited: the answer is read as it stands, and a later answer cannot change what was sent.
        #expect(s.extraFolders(main: "/work/infra") == ["/work/mine"])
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

    @Test func allowingAllFoldersSendsTheRootFolderAndOffSendsWhatWasChosen() {
        #expect(AllFoldersChoice.toSend(all: false, chosen: []).isEmpty)
        #expect(AllFoldersChoice.toSend(all: false, chosen: ["/work/ci-tools"]) == ["/work/ci-tools"])
        #expect(AllFoldersChoice.toSend(all: true, chosen: []) == ["/"])
        #expect(AllFoldersChoice.toSend(all: true, chosen: ["/work/ci-tools"]) == ["/"])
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
    private func folder(path: String = "/w/x", name: String = "x", shown: String? = nil, access: String? = nil, about: String? = nil,
                        dirty: Bool = false, others: [String] = [], whole: Bool = false) -> ApprovalFolder {
        ApprovalFolder(path: path, name: name, isRepo: true, dirty: dirty, shownPath: shown, access: access, about: about, otherAgents: others, onlyWholeFolder: whole)
    }

    @Test func withoutAFolderTheCardIsWhatItWasBefore() {
        let c = ApprovalChoices(approval(folder: nil))
        #expect(c.onceTitle == "Allow once" && c.sessionTitle == "Allow for this agent")
        #expect(c.folderTitle == nil && c.pathLine == nil && c.dirtyNote == nil && c.accessText == nil && c.aboutText == nil && c.otherAgentsNote == nil)
        #expect(c.allowsOnce && c.allowsAlways)
        #expect(c.sessionChoice == ApprovalChoices.Choice(decision: .session, openFolder: false))
        #expect(c.onceChoice == ApprovalChoices.Choice(decision: .once, openFolder: false))
    }

    @Test func withAFolderTheMainButtonOpensItAndOnceMeansOnlyThisFile() {
        let c = ApprovalChoices(approval(folder: folder()))
        #expect(c.folderTitle == "Allow x for this session")
        #expect(c.onceTitle == "Only this file")
        #expect(c.folderChoice == ApprovalChoices.Choice(decision: .session, openFolder: true))
        #expect(c.onceChoice == ApprovalChoices.Choice(decision: .once, openFolder: false))
        #expect(c.allowsOnce && c.allowsAlways)
        #expect(c.dirtyNote == nil && c.otherAgentsNote == nil && c.aboutText == nil)
    }

    @Test func theShownPathIsShownAndTheRealOneNeverWhenTheyDiffer() {
        let same = ApprovalChoices(approval(folder: folder(path: "/w/x")))
        #expect(same.pathLine == "/w/x")
        let differs = ApprovalChoices(approval(folder: folder(path: "/w/\u{202e}x", shown: #"/w/\u{202e}x"#)))
        #expect(differs.pathLine == #"/w/\u{202e}x"#)
        #expect(differs.pathLine != "/w/\u{202e}x")
    }

    @Test func accessIsAlwaysShownAsCoreWroteIt() {
        let text = "The agent gets full access to this folder and everything in it for this session."
        #expect(ApprovalChoices(approval(folder: folder(access: text))).accessText == text)
        #expect(ApprovalChoices(approval(folder: folder(access: nil))).accessText == nil)
    }

    @Test func aboutAppearsOnlyForASpecialFolder() {
        #expect(ApprovalChoices(approval(folder: folder(about: "This is your home folder."))).aboutText == "This is your home folder.")
        #expect(ApprovalChoices(approval(folder: folder(about: ""))).aboutText == nil)
    }

    @Test func aDirtyFolderSaysSo() {
        #expect(ApprovalChoices(approval(folder: folder(dirty: true))).dirtyNote == "It has uncommitted changes")
    }

    @Test func otherAgentsAreOneLine() {
        #expect(ApprovalChoices(approval(folder: folder(others: ["Fix lint"]))).otherAgentsNote == "Another agent has it open: Fix lint")
        #expect(ApprovalChoices(approval(folder: folder(others: ["A", "B"]))).otherAgentsNote == "Other agents have it open: A, B")
        #expect(ApprovalChoices(approval(folder: folder(others: ["A", "B", "C", "D", "E"]))).otherAgentsNote == "Other agents have it open: A, B, C and 2 more")
    }

    @Test func onlyTheWholeFolderOrDenyWhenTheToolCannotAllowOneFile() {
        let c = ApprovalChoices(approval(folder: folder(whole: true)))
        #expect(c.folderTitle == "Allow x for this session")
        #expect(!c.allowsOnce && !c.allowsAlways)
        #expect(c.folderChoice == ApprovalChoices.Choice(decision: .session, openFolder: true))
    }

    @Test func aLongNameIsShortenedInTheButtonButTheFullPathIsStated() {
        let name = String(repeating: "very-long-repository-name-", count: 5)
        let c = ApprovalChoices(approval(folder: folder(path: "/w/\(name)", name: name)))
        let title = try! #require(c.folderTitle)
        #expect(title.count < 60 && title.hasPrefix("Allow very-long") && title.hasSuffix("for this session"))
        #expect(c.pathLine == "/w/\(name)")
    }

    @Test func otherAgentsOnASessionAreOnePlainLine() {
        #expect(OtherAgentsNote.sessionLine([]) == nil)
        #expect(OtherAgentsNote.sessionLine(["Fix lint"]) == "Another agent works in this folder too: Fix lint")
        #expect(OtherAgentsNote.sessionLine(["A", "B"]) == "Other agents work in this folder too: A, B")
    }
}

@Suite struct ApprovalFolderDecodingTests {
    private func decode(_ json: String) throws -> ApprovalFolder { try CoreJSON.decoder.decode(ApprovalFolder.self, from: Data(json.utf8)) }

    @Test func theNewFieldsAreRead() throws {
        let f = try decode(#"{"path":"/h","shown_path":"/h","name":"h","access":"Full access.","about":"Home.","is_repo":false,"dirty":false,"other_agents":["A"],"only_whole_folder":true}"#)
        #expect(f.shownPath == "/h" && f.access == "Full access." && f.about == "Home." && f.otherAgents == ["A"] && f.onlyWholeFolder)
    }

    @Test func anOlderCoreLeavesThemOut() throws {
        let f = try decode(#"{"path":"/h","name":"h"}"#)
        #expect(f.shownPath == nil && f.access == nil && f.about == nil && f.otherAgents.isEmpty && !f.onlyWholeFolder)
        #expect(ApprovalChoices(Approval(id: "a", sessionId: "s", capability: .filesOutsideWorkspace, detail: "d", folder: f)).pathLine == "/h")
    }

    @Test func wrongTypesAreIgnored() throws {
        let f = try decode(#"{"path":"/h","name":"h","access":7,"about":[],"other_agents":"x","only_whole_folder":"yes"}"#)
        #expect(f.access == nil && f.about == nil && f.otherAgents.isEmpty && !f.onlyWholeFolder)
    }

    @Test func aSessionReadsTheOtherAgents() throws {
        let base = #""id":"s","name":"n","agent":"claude","workspace_kind":"scratch","path":"/p","host":"local","tmux_target":"t","policy":"balanced","state":"running","created_at":"2026-01-01T00:00:00Z""#
        let with = try CoreJSON.decoder.decode(Session.self, from: Data("{\(base),\"other_agents\":[\"A\",\"B\"]}".utf8))
        #expect(with.otherAgents == ["A", "B"])
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data("{\(base)}".utf8)).otherAgents.isEmpty)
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
        let a = try #require(store.approvals.first { $0.isPending && $0.folder != nil && $0.folder?.onlyWholeFolder != true })
        #expect(await store.answerFromNotification(sessionId: a.sessionId, decision: .once))
        #expect(server.state.sessions.first { $0.id == a.sessionId }?.extraFolders.contains(a.folder!.path) == false)
    }

    @Test func aNotificationNeverAllowsOneFileWhenOnlyTheWholeFolderCanBeAllowed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let a = try #require(store.approvals.first { $0.isPending && $0.folder?.onlyWholeFolder == true })
        #expect(await store.answerFromNotification(sessionId: a.sessionId, decision: .once) == false)
        #expect(store.approvals.first { $0.id == a.id }?.isPending == true)
        #expect(store.route == .agent(a.sessionId) && store.tab == .approvals)
        #expect(await store.answerFromNotification(sessionId: a.sessionId, decision: .deny))
    }

    @Test func theNoticeOfAWholeFolderApprovalOffersNoOneFileButton() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(gatedCases: true))
        try server.start(); defer { server.stop() }
        let notifier = RecordingNotifier()
        let store = makeStore(server: server, notifier: notifier)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let whole = try #require(store.approvals.first { $0.isPending && $0.folder?.onlyWholeFolder == true })
        let ordinary = try #require(store.approvals.first { $0.isPending && $0.folder != nil && $0.folder?.onlyWholeFolder != true })
        store.apply(.notice(kind: .approvalNeeded, title: "t", body: "b", sessionId: whole.sessionId))
        store.apply(.notice(kind: .approvalNeeded, title: "t", body: "b", sessionId: ordinary.sessionId))
        #expect(notifier.allowsOnce == [false, true])
    }

    @Test func theSampleHasAHomeFolderOtherAgentsAndAWholeFolderOnlyApproval() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let folders = store.approvals.filter(\.isPending).compactMap(\.folder)
        #expect(folders.contains { $0.about != nil && $0.shownPath != nil })
        #expect(folders.contains { !$0.otherAgents.isEmpty })
        #expect(folders.contains { $0.onlyWholeFolder })
        #expect(folders.allSatisfy { $0.access?.isEmpty == false })
        #expect(store.sessions.contains { !$0.otherAgents.isEmpty })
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
