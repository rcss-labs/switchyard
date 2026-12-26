import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct JumpSearchTests {
    private func entry(_ id: String, _ words: String, asks: Bool = false, ago: TimeInterval = 0, group: JumpGroup = .agents) -> JumpEntry {
        var entry = JumpEntry(id: id, group: group, title: id, detail: "", action: .agent(id), words: words)
        entry.asks = asks
        entry.latest = Date(timeIntervalSinceReferenceDate: -ago)
        return entry
    }

    @Test func everyWordMustOccurAndAWordsStartWins() {
        let entries = [entry("middle", "concert hall", asks: true), entry("start", "rotate cert", ago: 60), entry("asks", "cert check", asks: true, ago: 90),
                       entry("half", "rotate keys"), entry("late", "old cert", ago: 5)]
        #expect(JumpSearch.matches(entries, "CERT").map(\.id) == ["asks", "late", "start", "middle"])
        #expect(JumpSearch.matches(entries, "cert rot").map(\.id) == ["start"])
    }

    @Test func atMostSixOfAGroupAlsoOutOfManyHundred() {
        let many = (0..<500).map { entry("a\($0)", "agent \($0)") } + [entry("one", "agent", group: .inbox)]
        let found = JumpSearch.matches(many, "agent")
        #expect(found.filter { $0.group == .agents }.count == 6 && found.last?.id == "one")
    }

    @Test func aPartialPermissionIsNotOfferedYesInTheJumpFieldButAnOrdinaryOneIs() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.questions.terminal = { _ in RecordingTerminal() }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command; only its parts are known", text: "t", detail: "rm -rf build", incomplete: true))
        server.state.ask("s2", Question(id: "p2", kind: .permission, title: "Wants to run a command", text: "t", detail: "make", yesNo: false, brief: true))
        #expect(await waitUntil { store.openQuestions.count == 2 })
        let yes = store.jumpResults("answer").compactMap { entry -> String? in
            if case .answerYes(_, let key) = entry.action { key } else { nil }
        }
        #expect(yes == ["p2"])
    }

    @Test func aPermissionThatIsNotBriefIsNotOfferedYesInTheJumpField() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.questions.terminal = { _ in RecordingTerminal() }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "make\nrm -rf build"))
        #expect(await waitUntil { store.ask(for: "s1")?.kind == .permission })
        #expect(!store.jumpResults("answer").contains { if case .answerYes = $0.action { true } else { false } })
    }

    @Test func aBriefPermissionIsOfferedYesWithItsWholeCommand() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.questions.terminal = { _ in RecordingTerminal() }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "cargo test", brief: true))
        #expect(await waitUntil { store.ask(for: "s1")?.kind == .permission })
        let yes = store.jumpResults("answer").compactMap { entry -> String? in
            if case .answerYes = entry.action { entry.command } else { nil }
        }
        #expect(yes == ["cargo test"])
    }

    @Test func theJumpYesIsNotSentOnceTheQuestionIsNoLongerBrief() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.questions.terminal = { _ in RecordingTerminal() }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "cargo test", brief: true))
        #expect(await waitUntil { store.ask(for: "s1")?.kind == .permission })
        let entry = try #require(store.jumpResults("answer").first { if case .answerYes = $0.action { true } else { false } })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "rm -rf build\nmake"))
        #expect(await waitUntil { store.ask(for: "s1")?.detail == "rm -rf build\nmake" })
        store.jump(entry.action)
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.state.answers.isEmpty)
    }

    @Test func yesIsOfferedOnlyForAYesOrNoQuestionWithItsCommandAndAnswersIt() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "rm -rf build", yesNo: true, brief: true))
        server.state.ask("s2", Question(id: "pl", kind: .plan, title: "Has a plan", text: "1."))
        #expect(await waitUntil { store.openQuestions.count == 2 })

        // Nothing typed: who asks, and the usual things; no Yes.
        let empty = store.jumpResults("")
        #expect(empty.first.map { $0.session.map { ["s1", "s2"].contains($0.id) } ?? false } == true)
        #expect(!empty.contains { if case .answerYes = $0.action { true } else { false } })

        let yes = store.jumpResults("answer").filter { if case .answerYes = $0.action { true } else { false } }
        #expect(yes.map(\.command) == ["rm -rf build"])
        // Claude's hook takes it: no terminal is needed.
        terminal.canType = false
        #expect(store.jumpResults("answer").first?.action == yes[0].action)
        #expect(JumpSearch.preferred(store.jumpResults("answer"))?.action == yes[0].action)
        store.jump(yes[0].action)
        #expect(await waitUntil { server.state.answers.map(\.question) == ["p1"] })

        // Return takes the first that is chosen for it: never a new agent while anything else matches.
        for typed in ["refresh", "hosts", "cert"] {
            let chosen = JumpSearch.preferred(store.jumpResults(typed))
            #expect(chosen != nil && chosen?.action != .newAgent(task: typed), "\(typed)")
        }
        #expect(store.jumpResults("refresh").first { $0.group == .act }?.action == .refreshInbox)
        #expect(JumpSearch.preferred(store.jumpResults("paint the shed"))?.action == .newAgent(task: "paint the shed"))

        // Slack's ids mean nothing to anyone.
        let slack = store.jumpResults("cert").filter { $0.group == .inbox && $0.title.contains("staging cert") }
        #expect(!slack.isEmpty && slack.allSatisfy { !$0.detail.contains("/") })
    }
}
