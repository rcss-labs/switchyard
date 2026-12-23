import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct PullTests {
    private func setup(_ body: (FakeCoreServer, AppStore, RecordingTerminal) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.pulls.enabled = true
        server.state.pulls.views["s1"] = FakePulls.sample("s1")
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        store.pulls.interval = .milliseconds(50)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 && store.pulls.supported })
        try await body(server, store, terminal)
    }

    @Test func itIsAskedAgainWhileThePanelIsShownAndNeverWhenItIsNot() async throws {
        try await setup { server, store, _ in
            #expect(server.state.pulls.count("pulls.get") == 0)
            var visible = true
            let watching = Task { await store.watchPull("s1", visible: { visible }) }
            #expect(await waitUntil { server.state.pulls.count("pulls.get") >= 3 })
            #expect(store.pulls.views["s1"]?.pull?.number == 415)
            visible = false
            try await Task.sleep(for: .milliseconds(150))
            let hidden = server.state.pulls.count("pulls.get")
            try await Task.sleep(for: .milliseconds(200))
            #expect(server.state.pulls.count("pulls.get") == hidden)
            visible = true
            #expect(await waitUntil { server.state.pulls.count("pulls.get") > hidden })
            watching.cancel(); await watching.value
            let after = server.state.pulls.count("pulls.get")
            try await Task.sleep(for: .milliseconds(200))
            #expect(server.state.pulls.count("pulls.get") == after)
        }
    }

    @Test func sendTypesCoresStepsIntoTheAgentsTerminalUnlessItAsksSomething() async throws {
        try await setup { server, store, terminal in
            await store.loadPull("s1")
            store.pulls.selected["s1"] = ["c1"]
            // s1 works: no question is open.
            await store.sendPull("s1", checks: ["c1"])
            #expect(terminal.typed == [.paste("Check failed: Lint"), .key(.enter)], "\(terminal.typed)")
            #expect(store.pulls.selected["s1"] == nil && store.pulls.notes["s1"] == nil)

            server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "ls"))
            #expect(await waitUntil { store.session("s1")?.question != nil })
            await store.sendPull("s1", all: true)
            #expect(server.state.pulls.count("pulls.send") == 1 && store.pulls.notes["s1"] == "The agent asks something. Answer that first.")
        }
    }

    @Test func aMergeSendsTheCommitThatWasShownAndSaysWhatDidNotWork() async throws {
        try await setup { server, store, _ in
            await store.loadPull("s1")
            await store.mergePull("s1", method: .squash, headSha: "older")
            #expect(store.pulls.notes["s1"] == "the pull request has another commit now" && store.pulls.views["s1"]?.pull?.state == .open)
            await store.mergePull("s1", method: .squash, headSha: "4f2a9c1")
            #expect(store.pulls.views["s1"]?.pull?.state == .merged && store.pulls.notes["s1"] == nil)
        }
    }

    @Test func theStripHasThePullRequestAsSoonAsOneIsKnownAndAnAddressCanBePasted() async throws {
        try await setup { _, store, _ in
            let none = try #require(store.sessions.first { $0.prUrl == nil })
            #expect(!store.hasPull(none))
            #expect(!(await store.setPullURL(none.id, "https://example.com/x")))
            #expect(store.pulls.notes[none.id] == "That is not the address of a GitHub pull request.")
            #expect(await store.setPullURL(none.id, "https://github.com/acme/shop-api/pull/415"))
            #expect(await waitUntil { store.session(none.id).map { store.hasPull($0) } == true })
        }
    }

    @Test func aPullRequestNotificationOpensTheAgentWithItsPanel() async throws {
        try await setup { _, store, _ in
            store.openFromNotice(kind: .pullRequestChecks, sessionId: "s1", connector: nil)
            #expect(store.route == .agent("s1") && store.panel == .pull)
        }
    }

    @Test func aLogOfAVeryLongLineIsCutForDrawing() {
        let log = CheckLog(checkId: "c", text: String(repeating: "x", count: 5_000_000) + "\nerror: here")
        #expect(log.shownText.count < 3000 && log.shownText.hasSuffix("error: here"))
    }
}
