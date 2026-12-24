import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Circles".
@MainActor @Suite(.serialized) struct CirclesTests {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)
    private func circles(_ kind: CircleKind = .sameError, changed: Int? = 4) -> Circles {
        Circles(since: now.addingTimeInterval(-24 * 60), kind: kind, tries: 6, calls: 55, sample: "port 8080 already in use", changedAfterTry: changed)
    }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore, RecordingTerminal) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.circlesEnabled = enabled
        server.state.setCircles(circles(), on: "s3")
        try server.start()
        let store = makeStore(server: server)
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store, terminal)
    }

    private func count(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func theSentenceIsMadeFromTheNumbers() {
        #expect(circles().headline(now: now) == "This agent seems to go in circles for 24 min")
        #expect(circles().sentence(now: now) == "The same command failed 6 times with the same error. Nothing in the code changed since the fourth try.")
        #expect(circles(changed: nil).sentence(now: now) == "The same command failed 6 times with the same error.")
        #expect(circles(.noChange).sentence(now: now) == "It has worked for 24 minutes and 55 steps, and no file changed.")
    }

    @Test func itIsFineHoldsAndCanBeTakenBack() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.shownCircles(store.session("s3")!) != nil)
        await store.setCirclesQuiet("s3", true)
        #expect(store.session("s3")?.circlesQuiet == true)
        #expect(store.shownCircles(store.session("s3")!) == nil)
        await store.setCirclesQuiet("s3", false)
        #expect(store.session("s3")?.circlesQuiet == false)
    }

    @Test func theWordsAreTypedOnceAndNothingElseReachesTheAgent() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        store.tells.set("Look at the port.", for: "circles:s3")
        #expect(store.unsavedWork == ["Words for an agent are not sent."])
        server.delays = ["sessions.tell": .milliseconds(200)]
        async let first: Void = store.tells.send(to: "s3", key: "circles:s3")
        #expect(await waitUntil { store.tells.isSending("circles:s3") })
        await store.tells.send(to: "s3", key: "circles:s3")
        await first
        #expect(count(server, "sessions.tell") == 1)
        #expect(terminal.typed == [.paste("Look at the port."), .key(.enter)])
        #expect(store.tells.wasSent("circles:s3"))
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func wordsThatDoNotGoStayInTheField() async throws {
        let (server, store, terminal) = try await loaded(); defer { server.stop(); store.stop() }
        store.tells.set("Stop retrying.", for: "circles:s3")
        server.override = { method, _ in
            method == "sessions.tell" ? .failure(RPCFailure(CoreError.conflictCode, "It asks something in its terminal.")) : nil
        }
        await store.tells.send(to: "s3", key: "circles:s3")
        #expect(store.tells.problem("circles:s3") == "It asks something in its terminal.")
        #expect(store.tells.text("circles:s3") == "Stop retrying.")
        #expect(terminal.typed.isEmpty)
        // Without its terminal here nothing is asked of Core at all.
        server.override = nil
        store.questions.terminal = { _ in nil }
        await store.tells.send(to: "s3", key: "circles:s3")
        #expect(count(server, "sessions.tell") == 1)
        #expect(store.tells.problem("circles:s3") != nil)
    }

    @Test func whenTheSignEndsWordsStayAndSentIsForgotten() async throws {
        let (server, store, _) = try await loaded(); defer { server.stop(); store.stop() }
        await store.tells.send(to: "s3", key: "circles:s3")
        store.tells.set("Look at the port.", for: "circles:s3")
        await store.tells.send(to: "s3", key: "circles:s3")
        #expect(store.tells.wasSent("circles:s3"))
        var over = try #require(store.session("s3"))
        over.circles = nil
        server.broadcast(.sessionChanged(over))
        #expect(await waitUntil { store.session("s3")?.circles == nil })
        #expect(!store.tells.wasSent("circles:s3"))
        store.tells.set("And the log.", for: "circles:s3")
        #expect(store.tells.hasDraft("circles:s3"))
        store.tells.forget("circles:s3")
        #expect(store.unsavedWork.isEmpty)
        // The agent's page is gone: nothing is left to ask about at quit.
        store.tells.set("Too late.", for: "circles:s3")
        server.broadcast(.sessionRemoved(id: "s3"))
        #expect(await waitUntil { store.session("s3") == nil })
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func anOlderCoreShowsNoBar() async throws {
        let (server, store, _) = try await loaded(false); defer { server.stop(); store.stop() }
        #expect(!store.circlesSupported)
        #expect(store.shownCircles(store.session("s3")!) == nil)
    }
}
