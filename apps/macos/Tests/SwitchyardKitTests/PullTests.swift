import Foundation
import Testing
@testable import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct PullTests {
    private func setup(notifier: RecordingNotifier = RecordingNotifier(), _ body: (FakeCoreServer, AppStore, RecordingTerminal) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.pulls.enabled = true
        server.state.pulls.views["s1"] = FakePulls.sample("s1")
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, notifier: notifier)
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
            store.open(agent: "s1", panel: .pull)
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

    @Test func afterStopNothingOfTheOldPullRequestStays() async throws {
        try await setup { server, store, _ in
            await store.loadPull("s1")
            store.pulls.selected["s1"] = ["c1"]
            server.delays["pulls.get"] = .milliseconds(300)
            let late = Task { await store.loadPull("s1") }
            try await Task.sleep(for: .milliseconds(80))
            #expect(await store.setPullURL("s1", nil))
            await late.value
            #expect(store.pulls.views["s1"]?.pull == nil && store.pulls.selected["s1"] == nil)
        }
    }

    /// The panel of the agent left behind is still closing, and already given the next one.
    @Test func anAgentWhosePanelIsNotOpenIsNeitherReadNorTakenAsLookedAt() async throws {
        let notifier = RecordingNotifier()
        try await setup(notifier: notifier) { server, store, _ in
            store.open(agent: "s1", panel: .pull)
            store.open(agent: "s2")
            let watching = Task { await store.watchPull("s2") }
            try await Task.sleep(for: .milliseconds(200))
            watching.cancel(); await watching.value
            #expect(server.state.pulls.count("pulls.get") == 0 && notifier.withdrawn.isEmpty)
        }
    }

    @Test func aLateAnswerOfFollowDoesNotTakeTheOwnerBack() async throws {
        try await setup { server, store, _ in
            server.delays["pulls.set_url"] = .milliseconds(200)
            let other = "https://github.com/acme/shop-api/pull/415"
            store.open(agent: "s1", panel: .info)
            let following = Task { await store.followPull("s1", other) }
            try await Task.sleep(for: .milliseconds(60))
            store.open(agent: "s2")
            #expect(await following.value)
            #expect(store.route == .agent("s2") && store.panel == nil)
            #expect(store.toast?.message.hasSuffix("now follows the pull request.") == true)

            store.open(agent: "s1", panel: .info)
            #expect(await store.followPull("s1", other))
            #expect(store.route == .agent("s1") && store.panel == .pull)
        }
    }

    @Test func readyForReviewIsOnlyForThePullRequestThatWasShown() async throws {
        try await setup { server, store, _ in
            server.state.pulls.views["s1"] = FakePulls.sample("s1", state: .draft)
            await store.loadPull("s1")
            await store.readyPull("s1", url: "https://github.com/acme/shop-api/pull/9")
            #expect(store.pulls.notes["s1"] == "the pull request is another now; look at it again")
            #expect(server.state.pulls.views["s1"]?.pull?.state == .draft)
            await store.readyPull("s1", url: store.pulls.views["s1"]?.pull?.url)
            #expect(store.pulls.views["s1"]?.pull?.state == .open && store.pulls.notes["s1"] == nil)
        }
    }

    @Test func aNoteGoesWithItsCause() async throws {
        try await setup { server, store, _ in
            server.state.pulls.failure = RPCFailure(-32603, "GitHub does not answer")
            await store.loadPull("s1")
            #expect(store.pulls.notes["s1"] == "GitHub does not answer")
            await store.loadPull("s1")
            #expect(store.pulls.notes["s1"] == nil)

            server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "t", detail: "ls"))
            #expect(await waitUntil { store.session("s1")?.question != nil })
            await store.sendPull("s1", all: true)
            #expect(store.pulls.notes["s1"] != nil)
            // A good reading is not the cause of this one.
            await store.loadPull("s1")
            #expect(store.pulls.notes["s1"] != nil)
            server.state.finishTurn("s1", saying: "done")
            #expect(await waitUntil { store.pulls.notes["s1"] == nil })
        }
    }

    @Test func itsNotificationsAreWithdrawnWhenOutOfDateOrOpenedAndTheStripSaysThatItNeedsTheOwner() async throws {
        let notifier = RecordingNotifier()
        try await setup(notifier: notifier) { server, store, _ in
            func withdrawn(_ kind: NoticeKind) -> Bool { notifier.withdrawn.contains(PullNotice.id("s1", kind)) }
            #expect(!store.pullNeedsOwner("s1"))
            await store.loadPull("s1")
            #expect(store.pullNeedsOwner("s1"))
            #expect(!withdrawn(.pullRequestChecks) && !withdrawn(.pullRequestReview), "failed and asked: they are not out of date")
            #expect(withdrawn(.pullRequestReady))

            server.state.pulls.views["s1"] = FakePulls.sample("s1", merge: .ready, failing: false)
            await store.loadPull("s1")
            #expect(withdrawn(.pullRequestChecks) && withdrawn(.pullRequestReview))
            #expect(store.pullNeedsOwner("s1"), "ready to merge")

            let before = notifier.withdrawn.filter { $0 == PullNotice.id("s1", .pullRequestReady) }.count
            store.open(agent: "s1", panel: .pull)
            let watching = Task { await store.watchPull("s1") }
            #expect(await waitUntil { notifier.withdrawn.filter { $0 == PullNotice.id("s1", .pullRequestReady) }.count > before })
            watching.cancel(); await watching.value

            server.state.pulls.views["s1"] = FakePulls.sample("s1", state: .merged, merge: nil, failing: false)
            await store.loadPull("s1")
            #expect(!store.pullNeedsOwner("s1"))
        }
    }

    @Test func theStripIsMarkedFromTheAgentItselfBeforeAnythingWasAskedAndForARequestOfChanges() async throws {
        try await setup { server, store, _ in
            _ = try server.state.mutate("s1") { $0.pullNeedsYou = true }
            await store.reloadAll()
            #expect(store.pullNeedsOwner("s1"))
            #expect(server.state.pulls.count("pulls.get") == 0)

            var view = FakePulls.sample("s1", failing: false)
            view.pull?.changesRequested = true
            server.state.pulls.views["s1"] = view
            await store.loadPull("s1")
            #expect(store.pullNeedsOwner("s1"))
        }
    }

    @Test func aLogOfAVeryLongLineIsCutForDrawing() {
        let log = CheckLog(checkId: "c", text: String(repeating: "x", count: 5_000_000) + "\nerror: here")
        #expect(log.shownText.count < 3000 && log.shownText.hasSuffix("error: here"))
    }
}
