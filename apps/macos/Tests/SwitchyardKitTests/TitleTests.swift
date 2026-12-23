import Testing
@testable import SwitchyardKit

@Suite struct TitleTests {
    @Test func titleDropsTheKeyItAlreadyStartsWith() {
        #expect(AgentTitle.display(name: "DO-4631 Move dev Mongo", key: "DO-4631") == "Move dev Mongo")
        #expect(AgentTitle.display(name: "DO-4631: Move dev Mongo", key: "DO-4631") == "Move dev Mongo")
        #expect(AgentTitle.display(name: "do-4631 - Move", key: "DO-4631") == "Move")
    }
    @Test func titleKeepsNamesThatDoNotStartWithTheKey() {
        #expect(AgentTitle.display(name: "Try out a Rust CLI idea", key: "S4") == "Try out a Rust CLI idea")
        #expect(AgentTitle.display(name: "DO-46310 other", key: "DO-4631") == "DO-46310 other")
    }
    @Test func titleNeverBecomesEmpty() {
        #expect(AgentTitle.display(name: "DO-4631", key: "DO-4631") == "DO-4631")
    }
}
