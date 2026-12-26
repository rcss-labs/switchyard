import Testing
import UserNotifications
@testable import SwitchyardKit
@testable import Switchyard

/// What macOS is given for a question, and how what the owner did there reads. Banners themselves need a
/// bundle and a person.
@Suite struct AskNotificationTests {
    @Test func theNotificationHasTheQuestionsButtonsAndItsTextField() {
        let session = Session(id: "s", name: "n", agent: .claude, state: .waitingOnMe, waitingReason: .terminal)
        var asking = session
        asking.question = Question(id: "p", kind: .permission, title: "Wants to run a command", text: "t", detail: "ls", yesNo: true, brief: true)
        let notice = AskNotice.of(asking, ask: AgentAsk.of(asking)!, id: "ask-s-1", name: "n", canType: true, answers: .hook)
        let category = SystemNotifier.category(for: notice)
        #expect(category.identifier == "ask-s-1" && category.actions.map(\.title) == ["Yes", "No", "Reply…"])
        #expect(category.actions.last is UNTextInputNotificationAction)
        #expect(SystemNotifier.reply(category.actions[1].identifier, text: nil) == .button(1))
        #expect(SystemNotifier.reply(category.actions[2].identifier, text: "no, ask") == .text("no, ask"))
        #expect(SystemNotifier.reply(UNNotificationDefaultActionIdentifier, text: nil) == nil, "a click opens")
    }

    /// The notification goes to macOS a moment after it was asked for, and what an earlier run left is found by
    /// its id. Handing it to the system itself needs a bundle.
    @Test func onlyAWantedQuestionIsDeliveredAndAnEarlierRunsAreFound() {
        let first = AskNotice.of(Session(id: "s", name: "n", agent: .claude, state: .waitingOnMe, waitingReason: .question),
                                 ask: AgentAsk(key: "finished", kind: .finished, title: "t"), id: "ask-s-1", name: "n", canType: true, answers: .hook)
        var asked = AskedNotices()
        asked.put(first)
        #expect(asked.wants(first))
        asked.remove(first.id)
        #expect(!asked.wants(first), "its question ended meanwhile")
        var newer = first
        newer.body = "another"
        asked.put(newer)
        #expect(!asked.wants(first) && asked.wants(newer), "replaced")
        #expect(asked.leftOver(["ask-old-1", newer.id, "0C2E-44"]) == ["ask-old-1"])
    }
}
