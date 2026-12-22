import Foundation
import SwitchyardKit
import Testing

@Suite struct OtherComputersTests {
    private func session(on host: String, _ state: SessionState, _ reason: WaitingReason? = nil) -> Session {
        var s = Session(id: "s1", name: "x", agent: .claude, workspaceKind: .scratch, path: "/w/s1", state: state, waitingReason: reason, createdAt: Date())
        s.host = host
        return s
    }

    @Test func onlyAnAgentOnAnotherComputerIsToldThatSomethingIsNotAvailable() {
        #expect(OtherComputers.notYet("local") == nil)
        #expect(OtherComputers.notYet("build-box") == "Not available for agents on build-box yet")
    }

    @Test func noDraftPullRequestIsAskedForOnAnotherComputer() {
        var steps = FinishSteps()
        steps.openDraftPr = true; steps.exportToObsidian = true
        #expect(steps.possible(on: "local") == steps)
        let there = steps.possible(on: "build-box")
        #expect(!there.openDraftPr && there.exportToObsidian && there.commentBack == steps.commentBack)
    }

    @Test func theMachinePageSpeaksOfOtherComputersOnlyWhileAnAgentRunsThere() {
        #expect(OtherComputers.machineNote([session(on: "local", .running)]) == nil)
        #expect(OtherComputers.machineNote([session(on: "build-box", .running)]) == OtherComputers.notMeasured)
        #expect(OtherComputers.machineNote([session(on: "build-box", .done), session(on: "build-box", .waitingOnMe, .interrupted)]) == nil)
    }
}
