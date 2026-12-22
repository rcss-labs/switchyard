import Foundation
import Testing
@testable import SwitchyardKit

/// Which terminals start, and when (docs/direct-terminal.md section 6): two at a time, the one on
/// screen first, then the ones that were working, then the most recently used; agents that were not
/// used for three days wait for a click.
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

    @Test func anAgentUnusedForThreeDaysWaitsForAClickEvenOnScreen() {
        let all = [session("asleep", usedAgo: 3 * 86_400 + 60), session("awake", usedAgo: 3600)]
        var p = TerminalStartPlanner(maxActive: 4)
        all.forEach { p.want($0.id) }
        #expect(plan(&p, all) == ["awake"])
        #expect(p.isAsleep("asleep"))
        // the owner selects it
        let woke = p.wake("asleep")
        #expect(woke)
        #expect(!p.isAsleep("asleep"))
        #expect(plan(&p, all).isEmpty, "not started a second time")
        var q = TerminalStartPlanner()
        q.want("asleep")
        #expect(plan(&q, all, onScreen: "asleep").isEmpty, "selecting it does not start it")
        #expect(q.isAsleep("asleep"))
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

    @Test func queuedAndAsleepAreVisibleToTheScreen() {
        let all = ["a", "b", "c"].map { session($0) } + [session("z", usedAgo: 4 * 86_400)]
        var p = TerminalStartPlanner()
        all.forEach { p.want($0.id) }
        _ = plan(&p, all)
        #expect(p.isQueued("c"))
        #expect(p.isAsleep("z"))
        #expect(!p.isQueued("a"))
    }

    @Test func anAgentWhoseSessionIsGoneIsDropped() {
        var p = TerminalStartPlanner()
        p.want("ghost")
        #expect(plan(&p, []).isEmpty)
        #expect(!p.isQueued("ghost"))
    }
}

struct DirectPaneStateTests {
    private func session(_ state: SessionState = .running, terminal: TerminalStatus = .none, reason: WaitingReason? = nil) -> Session {
        Session(id: "a", name: "a", state: state, createdAt: Date(), terminal: terminal).with { $0.waitingReason = reason }
    }
    private func pane(_ s: Session, live: Bool = false, exited: Bool = false, queued: Bool = false, asleep: Bool = false) -> DirectPaneState {
        .of(s, terminalLive: live, terminalExited: exited, queued: queued, asleep: asleep)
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
    @Test func waitingAsleepAndStarting() {
        #expect(pane(session(terminal: .wanted), queued: true) == .waiting)
        #expect(pane(session(terminal: .wanted), asleep: true) == .asleep)
        #expect(pane(session(terminal: .wanted)) == .starting)
        #expect(pane(session(.preparing)) == .starting)
        #expect(pane(session(.done)) == .idle)
    }
    @Test func anEndedTerminalKeepsShowingItsLastOutput() { #expect(pane(session(.done), exited: true) == .terminal) }
    @Test func aCoreWithoutDirectTerminalsGetsAClearMessageInsteadOfASecondWay() {
        #expect(DirectPaneState.of(session(.running, terminal: .live), terminalLive: false, terminalExited: false, queued: false, asleep: false, coreOffers: false) == .coreTooOld)
        #expect(DirectWording.coreTooOld.contains("too old"))
    }
    @Test func theWordsAreTheSharedOnes() {
        #expect(DirectWording.answerInTerminal("Claude Code") == "Claude Code is asking something. Answer it in the terminal.")
        #expect(DirectWording.waiting == "Waiting to start. Other agents are starting first.")
    }
}

private extension Session { func with(_ change: (inout Session) -> Void) -> Session { var s = self; change(&s); return s } }
