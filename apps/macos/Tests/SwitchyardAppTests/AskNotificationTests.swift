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
        asking.question = Question(id: "p", kind: .permission, title: "Wants to run a command", text: "t", detail: "ls", yesNo: true)
        let notice = AskNotice.of(asking, ask: AgentAsk.of(asking)!, id: "ask-s-1", name: "n", canType: true)
        let category = SystemNotifier.category(for: notice)
        #expect(category.identifier == "ask-s-1" && category.actions.map(\.title) == ["Yes", "No", "Reply…"])
        #expect(category.actions.last is UNTextInputNotificationAction)
        #expect(SystemNotifier.reply(category.actions[1].identifier, text: nil) == .button(1))
        #expect(SystemNotifier.reply(category.actions[2].identifier, text: "no, ask") == .text("no, ask"))
        #expect(SystemNotifier.reply(UNNotificationDefaultActionIdentifier, text: nil) == nil, "a click opens")
    }
}
