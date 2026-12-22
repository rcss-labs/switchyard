import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// A question with buttons acts only when the owner really answers it. Closing it from code (the agent ended, the view
/// changed, Core went away) must never run a button's action: SwiftUI's own confirmationDialog runs the first button then.
@MainActor @Suite(.serialized) struct ConfirmationTests {
    private func question(_ log: Log) -> ConfirmationQuestion {
        ConfirmationQuestion(title: "Discard?", message: "It cannot be undone.", buttons: [
            ConfirmationButton(title: "Discard", role: .destructive) { log.calls.append("discard") },
            ConfirmationButton(title: "Cancel", role: .cancel) { log.calls.append("cancel") },
        ])
    }
    final class Log { var calls: [String] = [] }

    @Test func closingItFromCodeRunsNothing() {
        let log = Log(); let q = question(log)
        q.resolve(.closedByCode)
        #expect(log.calls.isEmpty)
        q.resolve(.button(0)) // and a late answer to a question that is gone does nothing either
        #expect(log.calls.isEmpty)
    }

    @Test func aClickRunsThatButtonOnce() {
        let log = Log(); let q = question(log)
        q.resolve(.button(0)); q.resolve(.button(0))
        #expect(log.calls == ["discard"])
    }

    @Test func cancelRunsOnlyItsOwnAction() {
        let log = Log(); let q = question(log)
        q.resolve(.button(1))
        #expect(log.calls == ["cancel"])
    }

    @Test func anAnswerOutsideTheButtonsRunsNothing() {
        let log = Log(); let q = question(log)
        q.resolve(.button(7))
        #expect(log.calls.isEmpty)
    }

    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: FakeCoreState.sample(finishedCases: true))
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        return (server, store)
    }

    @Test func theRemovalQuestionRemovesOnlyOnARealClick() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.requestRemoval(of: ["s12"], folderExists: { _ in true })
        let closedByCode = try #require(store.removalConfirmation())
        store.cancelRemoval()                 // the view closes the question from code
        closedByCode.resolve(.closedByCode)   // what the dialog bridge reports then
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.session("s12") != nil)

        store.requestRemoval(of: ["s12"], folderExists: { _ in true })
        let asked = try #require(store.removalConfirmation())
        #expect(asked.buttons.map(\.title) == ["Remove from list", "Cancel"])
        asked.resolve(.button(1))             // Cancel
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.session("s12") != nil)

        store.requestRemoval(of: ["s12"], folderExists: { _ in true })
        let confirmed = try #require(store.removalConfirmation())
        confirmed.resolve(.button(0))
        #expect(await waitUntil { store.session("s12") == nil })
    }

    @Test func aNewRequestReplacesTheOldQuestionAndAnswersToTheOldOneDoNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.requestRemoval(of: ["s12"], folderExists: { _ in true })
        let old = try #require(store.removalConfirmation())
        store.requestRemoval(of: ["s6", "s12"], folderExists: { _ in true })
        let new = try #require(store.removalConfirmation())
        #expect(new !== old)
        old.resolve(.button(0)) // the owner answered a question that was replaced: nothing
        try await Task.sleep(for: .milliseconds(300))
        #expect(store.session("s12") != nil && store.session("s6") != nil)
    }
}
