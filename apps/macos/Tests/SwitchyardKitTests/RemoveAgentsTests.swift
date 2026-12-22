import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Taking finished agents off the list (docs/api.md, "Removing sessions").
@MainActor @Suite(.serialized) struct RemoveAgentsTests {
    private func loaded(finishedCases: Bool = true, _ configure: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let state = FakeCoreState.sample(finishedCases: finishedCases)
        configure(state)
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        return (server, store)
    }

    @Test func onlyDoneAndFailedAgentsCanBeRemoved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        for id in ["s6", "s12", "s7", "s8"] { #expect(store.canRemove(try #require(store.session(id))), "\(id)") }
        for id in ["s1", "s2", "s3", "s4", "s5"] { #expect(!store.canRemove(try #require(store.session(id))), "\(id)") }
    }

    @Test func removingTakesTheAgentOffTheListAndCoreForgetsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let outcome = await store.removeFromList(["s6"])
        #expect(outcome?.removed == ["s6"])
        #expect(store.session("s6") == nil)
        #expect(!server.state.sessions.contains { $0.id == "s6" })
        // a fresh load (a reconnect or a restart of the app) does not bring it back
        await store.reloadAll()
        #expect(store.session("s6") == nil)
    }

    @Test func aRemovedAgentsInboxItemIsFreeToSendAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.inbox.first { $0.id == "i5" }?.sessionId == "s6")
        _ = await store.removeFromList(["s6"])
        #expect(await waitUntil { store.inbox.first { $0.id == "i5" }?.sessionId == nil })
    }

    @Test func anAgentStillRunningIsKeptWithCoresReasonAndIsToldToTheOwner() async throws {
        let (server, store) = try await loaded { $0.liveAgentIds = ["s7"] }; defer { server.stop(); store.stop() }
        let outcome = await store.removeFromList(["s7", "s6"])
        #expect(outcome?.removed == ["s6"])
        #expect(outcome?.kept.map(\.id) == ["s7"])
        #expect(store.session("s7") != nil)
        let toast = try #require(store.toast)
        #expect(toast.isError)
        #expect(toast.message.contains("still running"), "\(toast.message)")
        #expect(toast.message.contains(store.title(for: try #require(store.session("s7")))))
    }

    @Test func anOlderCoreHidesTheFeature() async throws {
        let (server, store) = try await loaded { $0.removeEnabled = false }; defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.removeSupported == false })
        #expect(!store.canRemove(try #require(store.session("s6"))))
        // the app does not offer it and does not call it again
        let before = server.receivedMethods.filter { $0 == "sessions.remove" }.count
        #expect(await store.removeFromList(["s6"]) == nil)
        #expect(server.receivedMethods.filter { $0 == "sessions.remove" }.count == before)
        #expect(store.toast == nil)
    }

    @Test func aCoreThatKnowsTheMethodShowsItFromTheStart() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.removeSupported == true)
        #expect(server.state.sessions.count == FakeCoreState.sample(finishedCases: true).sessions.count, "the probe removes nothing")
    }

    // MARK: Which agent is shown next

    @Test(arguments: [
        ("s12", "s7"),   // last of Done: the first of Failed follows
        ("s6", "s12"),   // the next one below
        ("s8", "s7"),    // the last of all: the one above
    ]) func removingTheSelectedAgentSelectsTheNextOne(removed: String, next: String) async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.open(agent: removed)
        _ = await store.removeFromList([removed])
        #expect(store.route == .agent(next))
    }

    @Test func removingAnotherAgentKeepsTheSelection() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.open(agent: "s1")
        _ = await store.removeFromList(["s6"])
        #expect(store.route == .agent("s1"))
    }

    @Test func removingEverythingThatWasSelectedAndNothingIsLeftOpensTheInbox() async throws {
        let (server, store) = try await loaded(finishedCases: false) { state in
            for id in ["s1", "s2", "s3", "s4", "s5", "s7", "s8"] { state.removeForTest(id) }
        }; defer { server.stop(); store.stop() }
        store.open(agent: "s6")
        _ = await store.removeFromList(["s6"])
        #expect(store.route == .inbox)
    }

    @Test func removeAllFinishedMeansTheDoneGroupOnly() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.finishedAgentIDs == ["s6", "s12"])
        store.searchText = "scratch"
        #expect(store.finishedAgentIDs == ["s12"], "what the search shows is what goes")
    }

    // MARK: The question

    @Test func theQuestionNamesTheAgentAndSaysFilesStayWithTheFolder() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let session = try #require(store.session("s6"))
        let prompt = store.removalPrompt(for: [session], folderExists: { _ in true })
        #expect(prompt.title.contains(store.title(for: session)))
        #expect(prompt.message.contains("not deleted"))
        #expect(prompt.message.contains(session.path))
        let gone = store.removalPrompt(for: [session], folderExists: { _ in false })
        #expect(gone.message.contains("not deleted") && !gone.message.contains(session.path))
    }

    @Test func theQuestionForSeveralNamesTheNumber() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let two = try ["s6", "s12"].map { try #require(store.session($0)) }
        let prompt = store.removalPrompt(for: two, folderExists: { _ in true })
        #expect(prompt.title.contains("2 finished agents"), "\(prompt.title)")
        #expect(prompt.message.contains("not deleted"))
        #expect(prompt.message.contains("2 folders"), "\(prompt.message)")
    }

    @Test func aNameWithMarkdownIsShownAsItIs() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var session = try #require(store.session("s6"))
        session.name = "**bold** [link](https://example.invalid) `code`"
        let prompt = store.removalPrompt(for: [session], folderExists: { _ in false })
        #expect(prompt.title.contains("**bold** [link](https://example.invalid) `code`"))
    }

    @Test func nothingIsRemovedUntilTheOwnerConfirms() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.requestRemoval(of: ["s6"])
        #expect(store.pendingRemoval?.ids == ["s6"])
        #expect(!server.receivedMethods.contains("sessions.remove") || server.receivedMethods.filter { $0 == "sessions.remove" }.count == 1, "only the probe")
        store.cancelRemoval()
        #expect(store.pendingRemoval == nil)
        #expect(store.session("s6") != nil)
        store.requestRemoval(of: ["s6"])
        await store.confirmRemoval()
        #expect(store.pendingRemoval == nil)
        #expect(store.session("s6") == nil)
    }

    @Test func requestingForAnAgentThatCannotBeRemovedAsksNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.requestRemoval(of: ["s1"])
        #expect(store.pendingRemoval == nil)
    }

    // MARK: Discard leaves a finished agent that can then be removed

    @Test func aDiscardedAgentStaysOnTheListAsDoneUntilItIsRemoved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.open(agent: "s4")
        #expect(await store.discard("s4"))
        #expect(store.session("s4")?.state == .done)
        #expect(store.route == .agent("s4"))
        #expect(store.canRemove(try #require(store.session("s4"))))
    }
}
