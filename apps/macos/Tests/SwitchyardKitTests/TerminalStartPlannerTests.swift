import Foundation
import Testing
@testable import SwitchyardKit

/// Which terminals start, and when (docs/direct-terminal.md section 6): two at a time, the one on
/// screen first, then the ones that were working, then the most recently used.
struct TerminalStartPlannerTests {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)
    private func session(_ id: String, usedAgo: TimeInterval = 60, working: Bool = false, state: SessionState = .running) -> Session {
        Session(id: id, name: id, state: state, createdAt: now.addingTimeInterval(-10 * 86_400),
                interruption: working ? Interruption(cause: .coreLost, wasWorking: true, at: now) : nil,
                lastEventAt: now.addingTimeInterval(-usedAgo))
    }
    private func plan(_ planner: inout TerminalStartPlanner, _ all: [Session], onScreen: String? = nil, at time: Date? = nil) -> [String] {
        planner.next(now: time ?? now, session: { id in all.first { $0.id == id } }, onScreen: onScreen)
    }

    @Test func twoStartAtATimeAndTheNextWaitForASignOfLife() {
        let all = ["a", "b", "c", "d"].enumerated().map { session($1, usedAgo: Double($0 + 1) * 60) }
        var p = TerminalStartPlanner()
        for s in all { p.want(s.id) }
        #expect(plan(&p, all) == ["a", "b"])
        #expect(plan(&p, all).isEmpty, "both slots are taken")
        // a reports its first event: its slot is free
        var a = all[0]; a.lastEventAt = now.addingTimeInterval(1)
        p.sawEvent(a, now: now.addingTimeInterval(1))
        #expect(plan(&p, all, at: now.addingTimeInterval(1)) == ["c"])
    }

    @Test func aSlotIsFreedAfterTenSecondsWithoutAnEvent() {
        let all = ["a", "b", "c"].map { session($0) }
        var p = TerminalStartPlanner()
        all.forEach { p.want($0.id) }
        #expect(plan(&p, all).count == 2)
        #expect(plan(&p, all, at: now.addingTimeInterval(9)).isEmpty)
        #expect(plan(&p, all, at: now.addingTimeInterval(10.5)).count == 1)
    }

    @Test func theAgentOnScreenGoesFirstThenTheOnesThatWereWorkingThenTheMostRecent() {
        let all = [session("old", usedAgo: 5000), session("recent", usedAgo: 10), session("was-working", usedAgo: 4000, working: true), session("shown", usedAgo: 9000)]
        var p = TerminalStartPlanner(maxActive: 4)
        all.forEach { p.want($0.id) }
        #expect(plan(&p, all, onScreen: "shown") == ["shown", "was-working", "recent", "old"])
    }

    @Test func startOpensATerminalWithoutAnOfferAndTheOfferOpensNoSecondOne() {
        let all = [session("a")]
        var p = TerminalStartPlanner()
        p.wake("a")
        p.want("a")
        #expect(plan(&p, all).isEmpty)
        p.ended("a")
        p.want("a")
        #expect(plan(&p, all) == ["a"])
    }

    @Test func aWantedAgentIsStartedOnceAndAgainAfterItsTerminalEnded() {
        let all = [session("a")]
        var p = TerminalStartPlanner()
        p.want("a"); p.want("a")
        #expect(plan(&p, all) == ["a"])
        p.want("a")
        #expect(plan(&p, all, at: now.addingTimeInterval(60)).isEmpty, "its terminal is still there")
        p.ended("a")
        p.want("a")
        #expect(plan(&p, all, at: now.addingTimeInterval(61)) == ["a"])
    }

    @Test func theOnesThatWaitAreVisibleToTheScreen() {
        let all = ["a", "b", "c"].map { session($0) }
        var p = TerminalStartPlanner()
        all.forEach { p.want($0.id) }
        _ = plan(&p, all)
        #expect(p.isQueued("c"))
        #expect(!p.isQueued("a"))
    }

    @Test func anOfferWaitsForAnAgentThatIsNotListedYetUntilItIsRemoved() {
        var p = TerminalStartPlanner()
        p.want("new")
        #expect(plan(&p, []).isEmpty)
        #expect(plan(&p, [session("new")]) == ["new"])
        p.want("ghost")
        #expect(plan(&p, []).isEmpty)
        p.ended("ghost")
        #expect(!p.isQueued("ghost"))
    }
}

struct DirectPaneStateTests {
    private func session(_ state: SessionState = .running, terminal: TerminalStatus = .none, reason: WaitingReason? = nil) -> Session {
        Session(id: "a", name: "a", state: state, createdAt: Date(), terminal: terminal).with { $0.waitingReason = reason }
    }
    private func pane(_ s: Session, live: Bool = false, exited: Bool = false, failed: Bool = false, queued: Bool = false) -> DirectPaneState {
        .of(s, terminalLive: live, terminalExited: exited, terminalFailed: failed, queued: queued)
    }

    @Test func aRunningTerminalIsShown() { #expect(pane(session(terminal: .live), live: true) == .terminal) }
    @Test func aRunHeldByAnotherWindowOffersBringItHere() {
        #expect(pane(session(terminal: .elsewhere)) == .elsewhere)
        #expect(pane(session(terminal: .live)) == .elsewhere, "live, but not in this app's widget")
    }
    @Test func anInterruptedAgentOffersContinueEvenWhenItsOldTerminalIsStillHere() {
        #expect(pane(session(.waitingOnMe, reason: .interrupted)) == .interrupted)
        #expect(pane(session(.waitingOnMe, reason: .interrupted), exited: true) == .interrupted)
    }
    /// Core brings an agent that was cut off back live; it waits for Continue in its running terminal.
    @Test func exactlyOneContinueIsOffered() {
        let cutOff = session(.waitingOnMe, terminal: .live, reason: .interrupted)
        let live = pane(cutOff, live: true)
        #expect(live == .terminal)
        #expect(DirectPaneState.bannerOffersContinue(cutOff, pane: live), "only the terminal is shown below")
        let stopped = session(.waitingOnMe, reason: .interrupted)
        #expect(pane(stopped) == .interrupted)
        #expect(!DirectPaneState.bannerOffersContinue(stopped, pane: pane(stopped)), "the card has the button")
        #expect(DirectPaneState.bannerOffersContinue(stopped, pane: nil), "on another tab")
        #expect(!DirectPaneState.bannerOffersContinue(session(.waitingOnMe, terminal: .live, reason: .question), pane: .terminal))
    }
    @Test func waitingAndStarting() {
        #expect(pane(session(terminal: .wanted), queued: true) == .waiting)
        #expect(pane(session(terminal: .wanted)) == .starting)
        #expect(pane(session(.preparing)) == .starting)
        #expect(pane(session(.done)) == .idle)
    }
    @Test func anAgentUnusedForThreeDaysShowsStart() {
        func old(_ state: SessionState = .waitingOnMe, hours: Double, terminal: TerminalStatus = .none, reason: WaitingReason? = nil) -> Session {
            session(state, terminal: terminal, reason: reason).with {
                $0.createdAt = Date().addingTimeInterval(-9 * 86_400); $0.lastEventAt = Date().addingTimeInterval(-hours * 3600)
            }
        }
        for state in [SessionState.waitingOnMe, .running, .planning] { #expect(pane(old(state, hours: 73)) == .asleep) }
        #expect(pane(old(hours: 73), exited: true) == .asleep, "nothing else would offer to start it again")
        #expect(pane(old(.running, hours: 71)) != .asleep)
        #expect(pane(session()) != .asleep, "made today and never used")
        // Whatever Core already does with it goes first.
        #expect(pane(old(hours: 73, terminal: .live), live: true) == .terminal)
        #expect(pane(old(hours: 73, terminal: .wanted)) == .starting)
        #expect(pane(old(hours: 73, terminal: .elsewhere)) == .elsewhere)
        #expect(pane(old(hours: 73, reason: .interrupted)) == .interrupted)
        #expect(pane(old(.done, hours: 73)) == .idle)
        #expect(pane(old(hours: 73), failed: true) == .terminal, "the terminal says why it could not be opened")
    }
    @Test func anEndedTerminalKeepsShowingItsLastOutput() { #expect(pane(session(.done), exited: true) == .terminal) }
    @Test func aCoreWithoutDirectTerminalsGetsAClearMessageInsteadOfASecondWay() {
        #expect(DirectPaneState.of(session(.running, terminal: .live), terminalLive: false, terminalExited: false, queued: false, coreOffers: false) == .coreTooOld)
        #expect(DirectWording.coreTooOld.contains("too old"))
    }
    @Test func theWordsAreTheSharedOnes() {
        #expect(DirectWording.answerInTerminal("Claude Code") == "Claude Code is asking something. Answer it in the terminal.")
        #expect(DirectWording.waiting == "Waiting to start. Other agents are starting first.")
    }
}

private extension Session { func with(_ change: (inout Session) -> Void) -> Session { var s = self; change(&s); return s } }
