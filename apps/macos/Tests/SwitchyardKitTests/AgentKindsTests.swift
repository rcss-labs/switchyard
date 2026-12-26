import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

private let openCode = AgentKind(rawValue: "opencode")!

struct AgentKindModelTests {
    @Test func aKindKeepsAnyWordAndNamesTheConstants() throws {
        let decoded = try CoreJSON.decoder.decode(AgentKind.self, from: Data(#""opencode""#.utf8))
        #expect(decoded == openCode && decoded.rawValue == "opencode")
        #expect(AgentKind.claude.rawValue == "claude" && AgentKind.codex.rawValue == "codex")
        #expect(AgentKind(rawValue: "") == nil)
        let data = try CoreJSON.encoder.encode(openCode)
        #expect(String(decoding: data, as: UTF8.self) == #""opencode""#)
    }

    @Test func aSessionOfAKindTheAppDoesNotKnowKeepsItsWord() throws {
        let session = Session(id: "s", name: "s", agent: openCode, workspaceKind: .scratch, path: "/p", state: .running, createdAt: Date())
        let data = try CoreJSON.encoder.encode(session)
        #expect(try CoreJSON.decoder.decode(Session.self, from: data).agent == openCode)
    }

    @Test func aRowTheAppCannotReadCostsOnlyItself() throws {
        let json = #"""
        {"kinds": [
          {"wire": "claude", "name": "Claude Code"},
          {"wire": "kiro"},
          "not a row",
          {"wire": "opencode", "name": "OpenCode", "abilities": {"answers": "api", "remote_control": false}}
        ]}
        """#
        let table = try CoreJSON.decoder.decode(AgentKinds.self, from: Data(json.utf8))
        #expect(table.rows.map(\.wire) == [.claude, openCode])
    }

    @Test func aProgramOfAKindTheAppDoesNotKnowIsKeptAndABrokenOneIsDropped() throws {
        let json = #"""
        [{"agent":"opencode","source":"found","path":"/b/opencode"},
         {"agent":"claude"}]
        """#
        let rows = try CoreJSON.decoder.decode([Lossy<AgentProgram>].self, from: Data(json.utf8)).compactMap(\.value)
        #expect(rows.map(\.agent) == [openCode])
    }
}

struct AgentKindTableTests {
    @Test func threeKindsAreOfferedInTheOrderOfTheTable() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.offered(keeping: nil) == [.claude, .codex, openCode])
        #expect(table.name(of: openCode) == "OpenCode")
    }

    @Test func anOlderCoreOffersClaudeAndCodex() {
        #expect(AgentKinds.builtIn.offered(keeping: nil) == [.claude, .codex])
        #expect(AgentKinds.builtIn.name(of: .codex) == "Codex")
    }

    @Test func aCurrentValueTheTableDoesNotListIsStillOffered() throws {
        let kiro = AgentKind(rawValue: "kiro")!
        let offered = try FakeKinds.threeKinds.offered(keeping: kiro)
        #expect(offered.last == kiro && offered.count == 4)
        #expect(try FakeKinds.threeKinds.offered(keeping: .codex).count == 3)
    }

    @Test func aKindTheTableDoesNotKnowIsNamedByItsWord() throws {
        let kiro = AgentKind(rawValue: "kiro")!
        #expect(try FakeKinds.threeKinds.name(of: kiro) == "kiro")
    }

    @Test func theOpenCodeStartFormSaysWhatItLacks() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.startNotes(for: openCode) == ["OpenCode uses its own default model.", "Not yet for OpenCode: limits, search, steps."])
        #expect(table.startNotes(for: .claude).isEmpty && table.startNotes(for: .codex).isEmpty)
    }

    @Test func openCodeOffersNoRemoteControlAndNoPictures() throws {
        let table = try FakeKinds.threeKinds
        #expect(!table.offersRemoteControl(openCode) && !table.offersPictures(openCode))
        #expect(table.offersRemoteControl(.claude) && table.offersPictures(.claude))
    }

    @Test func openCodePermissionsAreYesAndNoAndTakeNoTyping() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.permissionWords(for: openCode) == PermissionWords(yes: "Yes", no: "No"))
        #expect(!table.typesAnswers(openCode))
        #expect(table.permissionWords(for: .claude) == PermissionWords(yes: "Yes", no: "No") && table.typesAnswers(.claude))
        #expect(table.permissionWords(for: .codex) == PermissionWords(yes: "Yes", no: "No") && table.typesAnswers(.codex))
    }

    @Test func anUnknownAnswerWordOffersNoControls() throws {
        let json = #"{"kinds": [{"wire": "kiro", "name": "Kiro", "abilities": {"answers": "carrier_pigeon"}}]}"#
        let table = try CoreJSON.decoder.decode(AgentKinds.self, from: Data(json.utf8))
        let kiro = AgentKind(rawValue: "kiro")!
        #expect(table.answerWay(of: kiro) == .unknown)
        #expect(table.permissionWords(for: kiro) == nil && !table.typesAnswers(kiro))
        #expect(table.answerWay(of: AgentKind(rawValue: "gone")!) == .unknown)
    }
}

@MainActor @Suite(.serialized) struct AgentKindStoreTests {
    private func started(_ configure: (FakeCoreServer) -> Void = { _ in }) throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        configure(server)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        return (server, store)
    }

    @Test func connectingLoadsEveryKindTheCoreKnowsWithoutOpeningSettings() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.agentKinds.rows.count == 3 })
        #expect(store.agentKinds.offered(keeping: nil) == [.claude, .codex, openCode])
    }

    @Test func aCoreWithoutTheMethodOffersClaudeAndCodex() async throws {
        let (server, store) = try started { $0.state.kindsEnabled = false }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.loadAgentKinds()
        #expect(store.agentKinds.offered(keeping: nil) == [.claude, .codex])
    }

    @Test func aFailedHostCheckKeepsItsWordsForTheSheet() async throws {
        let (server, store) = try started { $0.state.hostCheckFailure = "buildbox is not connected" }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let words = await store.checkHost(localHostName)
        #expect(words?.contains("buildbox is not connected") == true)
        #expect(store.hostCheckErrors[localHostName] == words && store.hostChecks[localHostName] == nil)
    }

    @Test func theOpenCodePathOfAHostIsSaved() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var host = try #require(store.hosts.first { $0.name == localHostName })
        host.opencodePath = "/opt/bin/opencode"
        #expect(await store.saveHostPrograms(host))
        #expect(store.hosts.first { $0.name == localHostName }?.opencodePath == "/opt/bin/opencode")
        // An emptied path is told to Core: left out, it would stay.
        host.opencodePath = ""
        _ = try await store.client.saveHostPrograms(host)
        #expect(try await store.client.listHosts().first { $0.name == localHostName }?.opencodePath ?? "" == "")
    }

    @Test func aHostKeepsTheOpenCodePathCoreSends() throws {
        let json = #"{"name": "buildbox", "ssh_target": "ci@buildbox", "status": "connected", "opencode_path": "/o/opencode"}"#
        let host = try CoreJSON.decoder.decode(AgentHost.self, from: Data(json.utf8))
        #expect(host.opencodePath == "/o/opencode")
    }
}

struct OpenCodeNoticeTests {
    private let blind = "Switchyard cannot see what this agent does. It runs; answer it in its terminal."

    private func session(_ state: SessionState, waiting: WaitingReason? = nil, reason: String? = nil) -> Session {
        var s = Session(id: "s", name: "s", agent: openCode, workspaceKind: .scratch, path: "/p", state: state, createdAt: Date())
        s.waitingReason = waiting
        s.failureReason = reason
        return s
    }

    @Test func aRunningAgentShowsItsFailureReasonAsABanner() {
        #expect(session(.running, reason: blind).bannerReason == blind)
    }

    @Test func itStillShowsWhileTheAgentWaits() {
        #expect(session(.waitingOnMe, waiting: .terminal, reason: blind).bannerReason == blind)
    }

    @Test func aDoneOrReviewedAgentShowsNoBannerOfThisKind() {
        #expect(session(.done, reason: blind).bannerReason == nil)
        #expect(session(.review, reason: blind).bannerReason == nil)
    }

    @Test func aFailedOrInterruptedAgentShowsNoBannerOfThisKind() {
        #expect(session(.failed, reason: blind).bannerReason == nil)
        #expect(session(.waitingOnMe, waiting: .interrupted, reason: blind).bannerReason == nil)
        #expect(session(.running).bannerReason == nil)
    }

    @Test func theFirstStartOfOpenCodeSaysItOnce() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.firstStartNotice(for: openCode, alreadyShown: false) == AgentKinds.openCodeAsksLess)
        #expect(table.firstStartNotice(for: openCode, alreadyShown: true) == nil)
        #expect(table.firstStartNotice(for: .claude, alreadyShown: false) == nil)
    }
}

struct RulesFileTests {
    @Test func theRulesTabNamesTheFileTheKindsRulesFileNames() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.rulesIntro(for: .claude).hasPrefix("Global, then repo, then folder. Claude Code reads CLAUDE.md; "))
        #expect(table.rulesIntro(for: .codex).contains("Codex reads AGENTS.md; "))
        #expect(table.rulesIntro(for: AgentKind.openCode).contains("OpenCode reads AGENTS.md; "))
        let kiro = AgentKind(rawValue: "kiro")!
        let json = #"{"kinds": [{"wire": "kiro", "name": "Kiro", "rules_file": "KIRO.md"}]}"#
        let other = try CoreJSON.decoder.decode(AgentKinds.self, from: Data(json.utf8))
        #expect(other.rulesIntro(for: kiro).contains("Kiro reads KIRO.md; "))
    }
}

struct RulesColumnsTests {
    @Test func theOtherColumnNamesTheFileItHolds() throws {
        let table = try FakeKinds.threeKinds
        let files = [RuleFile(scope: .global, path: "/h/.claude/CLAUDE.md", agent: .claude, content: "a"),
                     RuleFile(scope: .repo, path: "/r/CLAUDE.md", agent: .claude, content: "b"),
                     RuleFile(scope: .repo, path: "/r/AGENTS.md", agent: .codex, content: "c")]
        let codex = table.rulesColumns(files, for: .codex)
        #expect(codex.own.map(\.path) == ["/r/AGENTS.md"] && codex.other.count == 2 && codex.otherTitle == "CLAUDE.md")
        let kiro = AgentKind(rawValue: "kiro")!
        let kiroColumns = table.rulesColumns(files, for: kiro)
        #expect(kiroColumns.own.isEmpty && kiroColumns.otherTitle == "AGENTS.md, CLAUDE.md")
    }

    @Test func aFileNamedAsTheKindsRulesFileIsOwnEvenOfAnotherKind() throws {
        let table = try FakeKinds.threeKinds
        let files = [RuleFile(scope: .repo, path: "/r/AGENTS.md", agent: .codex, content: "c")]
        #expect(table.rulesColumns(files, for: openCode).own.map(\.path) == ["/r/AGENTS.md"])
    }
}

struct AgentKindNamesTests {
    @Test func aKindIsNamedInASentenceByItsShortNameOrItsTableName() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.shortName(of: .claude) == "Claude" && table.shortName(of: .codex) == "Codex")
        #expect(table.shortName(of: openCode) == "OpenCode")
    }

    @Test func theDrafterIsClaudeUnlessTheDefaultAgentAsksShortQuestions() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.drafterName(defaultAgent: .codex) == "Codex")
        #expect(table.drafterName(defaultAgent: openCode) == "Claude")
        #expect(table.drafterName(defaultAgent: nil) == "Claude")
    }
}

struct UsageBucketTests {
    @Test func aKindTheAppDoesNotKnowIsOtherAgentsAndAMissingAgentIsDeleted() {
        let kiro = AgentKind(rawValue: "kiro")!
        #expect(UsageBucket(kiro) == .other && UsageBucket(kiro).label == "Other agents")
        #expect(UsageBucket(nil) == .deleted && UsageBucket(nil).label == "Deleted agents")
    }
}

struct AgentNotesTests {
    private static let sentence = "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise."
    private static let json = #""id":"s","name":"n","agent":"opencode","host":"local","workspace_kind":"scratch","path":"/p","state":"running","created_at":"2026-01-01T00:00:00Z""#

    private func session(_ agent: AgentKind, openedBy: OpenedBy? = nil) -> Session {
        var s = Session(id: "s", name: "n", agent: agent, workspaceKind: .scratch, path: "/p", state: .running, createdAt: Date())
        s.openedBy = openedBy
        return s
    }

    @Test func everyOpenCodeAgentSaysThatItDoesNotAsk() throws {
        let table = try FakeKinds.threeKinds
        #expect(table.info(openCode)?.asksLess == Self.sentence)
        #expect(table.info(.claude)?.asksLess == nil && table.info(.codex)?.asksLess == nil)
        #expect(AgentNotes.lines(for: session(openCode), kinds: table) == [Self.sentence])
        #expect(AgentNotes.lines(for: session(.claude), kinds: table).isEmpty)
    }

    @Test func anAgentSaysWhoOpenedIt() throws {
        let table = AgentKinds.builtIn
        #expect(AgentNotes.lines(for: session(.claude, openedBy: OpenedBy(agent: "Planner\n  one", host: "local")), kinds: table)
            == ["Opened by the agent Planner one"])
        #expect(AgentNotes.lines(for: session(.claude, openedBy: OpenedBy(agent: nil, host: "local")), kinds: table)
            == ["Not opened in the app"])
        #expect(AgentNotes.lines(for: session(.claude), kinds: table).isEmpty)
        let threeKinds = try FakeKinds.threeKinds
        #expect(AgentNotes.lines(for: session(openCode, openedBy: OpenedBy(agent: nil, host: "local")), kinds: threeKinds)
            == [Self.sentence, "Not opened in the app"])
    }

    @Test func anOlderCoreShowsNoNotes() throws {
        let olderTable = try CoreJSON.decoder.decode(AgentKinds.self, from: Data(#"{"kinds":[{"wire":"opencode","name":"OpenCode"}]}"#.utf8))
        #expect(AgentNotes.lines(for: session(openCode), kinds: olderTable).isEmpty)
        let unreadable = try CoreJSON.decoder.decode(Session.self, from: Data("{\(Self.json),\"opened_by\":\"planner\"}".utf8))
        #expect(unreadable.openedBy == nil)
        #expect(AgentNotes.lines(for: unreadable, kinds: olderTable).isEmpty)
    }
}
