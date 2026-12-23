import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite struct WhatItIsAboutTests {
    private func summary(_ question: Question) -> String? {
        var session = Session(id: "s", name: "n", state: .waitingOnMe, waitingReason: .terminal)
        session.question = question
        return AgentAsk.of(session)?.summary
    }

    @Test func aClosedLineSaysWhatTheQuestionIsAbout() {
        #expect(summary(Question(id: "p", kind: .permission, title: "Wants to run a command", text: "t", detail: "make clean\nmake all"))
                == "Wants to run a command: make clean")
        let region = ChoiceQuestion(question: "Which region?", header: "Region", options: [])
        #expect(summary(Question(id: "c", kind: .choice, title: "Asks you a question", text: "", questions: [region])) == "Which region?")
        #expect(summary(Question(id: "m", kind: .message, title: "Should I apply it?", text: "Long.\nShould I apply it?")) == "Should I apply it?")
    }

    @Test func anAgentFromSlackIsNamedByItsChannelNeverByTheId() {
        let store = makeStore(server: FakeCoreServer(socketPath: tempSocketPath()))
        let item = SourceItem(id: "i", source: .slack, externalId: "C04/1734.221", url: "u", title: "Cert expiry", body: "", status: "")
        store.inbox = [item]
        let session = Session(id: "s", name: "C04/1734.221 Cert expiry", sourceItemId: "i")
        #expect(store.key(for: session) == "Slack" && store.title(for: session) == "Cert expiry")
    }
}
