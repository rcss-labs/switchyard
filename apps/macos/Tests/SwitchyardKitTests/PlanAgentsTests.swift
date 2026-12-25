import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The plan, one agent at a time. The cases are those of the KDE app (`tst_plan.cpp`), on its busy day: eight agents,
/// one with 11 steps in 3 goals, one asking, one failed, two finished, a goal that two share and one that nobody has.
@MainActor @Suite(.serialized) struct PlanAgentsTests {
    nonisolated private static func step(_ id: String, _ title: String, _ state: PlanState, _ session: String = "", by: String? = nil, note: String? = nil) -> PlanStep {
        PlanStep(id, title, state, sessionId: session.isEmpty ? nil : session, by: by, note: note)
    }

    nonisolated private static func busy() -> Plan {
        let s = step
        let release = [
            PlanGoal("api", "Deploy runs in Core", sessionIds: ["yum"], steps: [
                s("types", "Shared types of the runs", .done, "yum", nil, nil), s("client", "Client for the Yumdrake API", .done, "yum", nil, nil),
                s("login", "Sign-in of the agents", .done, "yum", nil, nil), s("relay", "Relay to hosts", .done, "yum", nil, nil)]),
            PlanGoal("apps", "The screens of the three apps", sessionIds: ["yum"], steps: [
                s("kde", "KDE settings", .done, "yum", nil, nil), s("gnome", "GNOME settings", .done, "yum", nil, nil),
                s("mac", "macOS settings", .done, "yum", nil, nil), s("review", "Final review", .running, "yum", "Core reviewer", nil)]),
            PlanGoal("ship", "Release 0.1.20", sessionIds: ["yum"], steps: [
                s("notes", "What is new in 0.1.20", .todo, "yum", nil, nil), s("merge", "Merge", .todo, "yum", nil, nil),
                s("tag", "Release 0.1.20", .todo, "yum", nil, nil)]),
            PlanGoal("notes", "Release notes", sessionIds: ["helper"], steps: [
                s("draft", "Draft", .done, "helper", nil, nil), s("ask", "Choose what to say", .waiting, "helper", nil, "Two wordings are ready."),
                s("final", "Publish with the release", .todo, "helper", nil, nil)]),
            PlanGoal("timeline", "Timeline that can be read", sessionIds: ["timeline"], steps: [
                s("repro", "Show the overlap", .done, "timeline", nil, nil), s("rows", "One row each", .done, "timeline", nil, nil),
                s("dark", "Colours", .running, "timeline", nil, nil), s("narrow", "Narrow window", .todo, "timeline", nil, nil),
                s("pics", "Pictures for you", .todo, "timeline", nil, nil)])]
        let infra = [
            PlanGoal("docdb", "DocumentDB in dev", sessionIds: ["docdb"], steps: [s("module", "Module", .done, "docdb", nil, nil), s("move", "Move", .done, "docdb", nil, nil)]),
            PlanGoal("ami", "New base AMI", sessionIds: ["ami"], steps: [s("bake", "Bake", .done, "ami", nil, nil), s("roll", "Roll out", .done, "ami", nil, nil)]),
            PlanGoal("image", "Stable Jenkins agent image", sessionIds: ["jenkins"], steps: [
                s("find", "Find why it fails", .done, "jenkins", nil, nil), s("fix", "Pin the plugin versions", .failed, "jenkins", nil, nil),
                s("roll", "Roll out the image", .todo, "jenkins", nil, nil)]),
            PlanGoal("cluster", "Dev cluster scales by itself", sessionIds: ["eks", "state"], steps: [
                s("asg", "Autoscaling policy", .running, "eks", nil, nil), s("move", "Move the state", .running, "state", nil, nil),
                s("plan", "Plan in TerraDuckTel", .todo, "eks", nil, nil), s("both", "Check both clusters", .todo, "", nil, nil)])]
        let later = [PlanGoal("later", "Clean up old scratch agents", steps: [s("list", "List them", .todo, "", nil, nil)])]
        let since = Date().addingTimeInterval(-240)
        return Plan(groups: [PlanGroup("release", "Version 0.1.20", goals: release), PlanGroup("infra", "Infrastructure", goals: infra),
                             PlanGroup("later", "Later", goals: later)],
                    waits: [PlanWait(kind: "question", sessionId: "helper", title: "Answer the question", since: since, questionId: "q1"),
                            PlanWait(kind: "step", sessionId: "helper", title: "Choose what to say", text: "Two wordings are ready.", since: since, goal: "notes", step: "ask")])
    }

    nonisolated private static func agents() -> [Session] {
        func agent(_ id: String, _ name: String, _ state: SessionState, _ kind: AgentKind = .claude, _ repo: String = "switchyard") -> Session {
            Session(id: id, name: name, agent: kind, repoPath: "/home/sam/code/\(repo)", state: state)
        }
        var yum = agent("yum", "Yumdrake in Switchyard", .running)
        yum.progress = RunProgress(workingSince: Date().addingTimeInterval(-2 * 3600 - 90))
        var helper = agent("helper", "Codex helper", .waitingOnMe, .codex)
        var jenkins = agent("jenkins", "Jenkins agent image", .failed, .claude, "infra")
        jenkins.failureReason = "The agent's terminal ended with status 1.\nMore."
        return [yum, helper, agent("timeline", "Timeline fix", .running), agent("docdb", "Move dev Mongo", .done, .claude, "infra"),
                agent("ami", "Rotate the AMI", .done, .codex, "infra"), jenkins, agent("eks", "EKS autoscaling", .running, .claude, "infra"),
                agent("state", "Terraform state move", .running, .claude, "infra")]
    }

    private func loaded(picked: String? = nil, plan: Plan = PlanAgentsTests.busy(),
                        sessions: [Session] = PlanAgentsTests.agents()) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.planEnabled = true
        server.state.plan = plan
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded && store.plan.plan != nil })
        store.sessions = sessions
        store.plan.wanted = picked
        store.route = .plan
        store.plan.entered()
        return (server, store)
    }

    private func left(_ store: AppStore) -> [String] {
        let list = store.plan.agents
        var out = ["all \(list.done)/\(list.total)"]
        var group: PlanAgentGroup?
        for line in list.lines {
            if line.group != group { group = line.group; out.append(line.group.title) }
            out.append([line.id, line.count, line.badge > 0 ? "!\(line.badge)" : nil].compactMap { $0 }.joined(separator: " "))
        }
        if list.noAgent { out.append("No agent") }
        return out
    }

    private func page(_ store: AppStore) -> [String] {
        store.plan.agentPage.map { row in
            switch row {
            case .section(let kind, let count, _, _): "\(kind)".uppercased() + (count > 0 ? " \(count)" : "")
            case .goal(_, let goal): "[\(goal.title)]"
            case .wait(_, let wait, _): "? \(wait.title)"
            case .step(_, let step, _, _): step.title
            case .more(let rest, let open): open ? "Show less" : "\(rest) more to come"
            case .empty: "No steps yet."
            }
        }
    }

    @Test func theAgentsAreListedByWhatTheyNeedWithTheirOwnCounts() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(left(store) == ["all 15/31", "Needs you", "helper 1/3 !2", "jenkins 1/3", "Working", "yum 7/11", "timeline 2/5",
                                "eks 0/2", "state 0/1", "Finished", "docdb 2/2", "ami 2/2", "No agent"])
        #expect(store.plan.agents.lines.map(\.tone).prefix(3) == [.attention, .bad, .good])
        #expect(store.plan.agents.choices == ["all", "helper", "jenkins", "yum", "timeline", "eks", "state", "docdb", "ami", "none"])
    }

    @Test func anAgentsPageHoldsItsOwnStepsInOrder() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        #expect(store.plan.choice == "yum")
        #expect(page(store) == ["NOW", "[The screens of the three apps]", "Final review", "NEXT", "[Release 0.1.20]",
                                "What is new in 0.1.20", "Merge", "Release 0.1.20", "DONE 7"])
        store.plan.unfold("done")
        #expect(page(store).count == 9 + 7 + 2)
        let head = try #require(store.plan.agentHead(now: Date()))
        #expect(head.name == "Yumdrake in Switchyard")
        #expect(head.line == "Claude · switchyard · working for 2 h 1 min")
        #expect(head.canOpen && head.canAsk && head.goal == nil && head.failure == nil)
    }

    @Test func aSharedGoalGivesEachAgentItsSteps() async throws {
        let (server, store) = try await loaded(picked: "eks"); defer { server.stop(); store.stop() }
        #expect(page(store) == ["NOW", "Autoscaling policy", "NEXT", "Plan in TerraDuckTel"])
        #expect(store.plan.agentHead(now: Date())?.goal?.title == "Dev cluster scales by itself")
        store.plan.choose("state")
        #expect(page(store) == ["NOW", "Move the state"])
        store.plan.choose("none")
        #expect(page(store) == ["NEXT", "[Clean up old scratch agents]", "List them"])
        #expect(store.plan.agentHead(now: Date())?.line == "Goals that no agent works on")
    }

    @Test func whatWaitsForYouStandsFirstAndOnce() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.plan.choice == "helper")
        #expect(page(store) == ["WAITS 2", "? Answer the question", "? Choose what to say", "NEXT", "Publish with the release", "DONE 1"])
        guard case .wait(_, _, let step) = store.plan.agentPage[2] else { Issue.record("no wait"); return }
        #expect(step?.goal == "notes" && step?.step.note == "Two wordings are ready.")
        store.plan.choose("jenkins")
        #expect(page(store) == ["FAILED 1", "Pin the plugin versions", "NEXT", "Roll out the image", "DONE 1"])
        #expect(store.plan.agentHead(now: Date())?.failure == "The agent's terminal ended with status 1.")
        #expect(store.plan.agentHead(now: Date())?.canAsk == false)
    }

    @Test func manyStepsToComeAreFolded() async throws {
        let steps = (1...6).map { Self.step("\($0)", "Step \($0)", .todo, "yum") } + [Self.step("s", "Skipped one", .skipped, "yum")]
        let plan = Plan(groups: [PlanGroup("g", "G", goals: [PlanGoal("o", "Big", sessionIds: ["yum"], steps: steps)])])
        let (server, store) = try await loaded(picked: "yum", plan: plan); defer { server.stop(); store.stop() }
        #expect(page(store) == ["NEXT", "Step 1", "Step 2", "Step 3", "3 more to come", "DONE"])
        guard case .section(_, _, let skipped, let open) = store.plan.agentPage.last else { Issue.record("no section"); return }
        #expect(skipped == 1 && open == false)
        store.plan.unfold("next")
        #expect(page(store).count == 9)
        #expect(page(store)[7] == "Show less")
    }

    @Test func thePickIsKeptAndOneThatIsGoneFallsBack() async throws {
        let (server, store) = try await loaded(picked: "timeline"); defer { server.stop(); store.stop() }
        store.plan.choose("yum")
        #expect(store.plan.wanted == "yum")
        store.plan.chooseNext(1)
        #expect(store.plan.choice == "timeline")
        store.plan.chooseNext(-2)
        #expect(store.plan.choice == "jenkins")
        // Coming back opens on it again.
        store.plan.left()
        store.plan.entered()
        #expect(store.plan.choice == "jenkins")
        var renamed = Self.busy()
        renamed.groups[1].goals.remove(at: 2)
        server.state.plan = renamed
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.choice == "helper" })
        #expect(store.plan.wanted == "jenkins", "a fallback is not a pick")
    }

    @Test func theFirstTimeWithNothingNeededItIsTheFirstThatWorks() async throws {
        var plan = Self.busy()
        plan.waits = []
        var sessions = Self.agents()
        sessions[1].state = .running
        sessions[5].state = .done
        let (server, store) = try await loaded(plan: plan, sessions: sessions); defer { server.stop(); store.stop() }
        #expect(store.plan.choice == "yum")
    }

    @Test func anEmptyPlanShowsAllAgents() async throws {
        let (server, store) = try await loaded(picked: "yum", plan: Plan()); defer { server.stop(); store.stop() }
        #expect(store.plan.choice == "all")
        #expect(left(store) == ["all 0/0"])
        #expect(store.plan.agentPage.isEmpty)
        // The rule found nothing: it is applied again on the next reading.
        server.state.plan = Self.busy()
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.choice == "yum" })
    }

    @Test func anAgentsNewStateMovesItsLineButNotTheChoice() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        store.sessions[0].state = .failed
        store.plan.settle()
        #expect(left(store)[3] == "yum 7/11")
        #expect(store.plan.choice == "yum")
        #expect(store.plan.agentHead(now: Date())?.line.hasSuffix("failed") == true)
    }

    @Test func aGoneAgentIsNamedByItsGoal() async throws {
        let (server, store) = try await loaded(picked: "eks", sessions: []); defer { server.stop(); store.stop() }
        let head = try #require(store.plan.agentHead(now: Date()))
        #expect(head.name == "Dev cluster scales by itself" && head.line == "This agent is gone")
        #expect(!head.canOpen && !head.canAsk)
        #expect(store.plan.agents.lines.first { $0.id == "eks" }?.gone == true)
    }

    @Test func thePickIsSavedInTheViewState() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let saved = UserDefaultsViewStateStore(defaults: freshDefaults())
        let store = makeStore(server: server, viewState: saved)
        store.plan.choose("jenkins")
        #expect(makeStore(server: server, viewState: saved).plan.wanted == "jenkins")
    }

    @Test func aRowOfTheListIsReadAsASentence() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let list = store.plan.agents
        #expect(list.spoken == "All agents, 15 of 31 done")
        #expect(list.lines[0].spoken == "Codex helper, needs you, 1 of 3 done, 2 waiting for you")
        #expect(list.lines[1].spoken == "\(list.lines[1].name), needs you, 1 of 3 done")
        var bare = list.lines[1]
        bare.count = nil
        #expect(bare.spoken == "\(bare.name), needs you")
    }

    /// No button is offered that would do nothing.
    @Test func aStepLeadsSomewhereOnlyWithALinkOrAnAgentThatIsThere() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        func step(_ session: String?, _ link: PlanLink? = nil) -> PlanStep { PlanStep("a", "A", .waiting, sessionId: session, link: link) }
        #expect(store.plan.leadsSomewhere(step("yum")))
        #expect(!store.plan.leadsSomewhere(step(nil)))
        #expect(!store.plan.leadsSomewhere(step("removed")))
        #expect(store.plan.leadsSomewhere(step("removed", PlanLink("release", text: "v1", url: "https://example.com/r"))))
        #expect(!store.plan.leadsSomewhere(step(nil, PlanLink("release", text: "v1", url: "file:///etc/hosts"))))
    }

    @Test func aStepOnItsAgentsOwnPageSaysLess() {
        let agent = Self.agents()[0]
        let running = PlanStep("a", "Final review", .running, sessionId: "yum", by: "Core reviewer")
        #expect(running.detail(now: Date(), agent: agent) == "running · Yumdrake in Switchyard · Core reviewer")
        #expect(running.detail(now: Date(), agent: agent, alone: true) == "running · Core reviewer")
        #expect(PlanStep("b", "Merge", .todo).detail(now: Date(), agent: agent, alone: true) == "")
    }

    private func seen(_ server: FakeCoreServer, after: () -> Void) async throws -> Int {
        after()
        try await Task.sleep(for: .milliseconds(300))
        return server.state.planSeenCount
    }

    @Test func lookingAtSingleAgentsOnlyMarksNothingAsSeen() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        try await Task.sleep(for: .milliseconds(200))
        store.plan.choose("jenkins")
        #expect(try await seen(server) { store.route = .inbox } == 0)
    }

    /// All agents counts only when it was shown after a reading, and only for that visit.
    @Test func leavingMarksAsSeenWhenAllAgentsWasShownInThisVisit() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        try await Task.sleep(for: .milliseconds(200))
        store.plan.choose("all")
        store.plan.choose("yum")
        #expect(try await seen(server) { store.route = .inbox } == 1)
        store.route = .plan
        try await Task.sleep(for: .milliseconds(200))
        #expect(try await seen(server) { store.plan.left() } == 1)
    }

    /// Core sends a step wait's note as its text; a question's title is the agent's name, which the page's header says.
    @Test func aWaitsCardSaysNothingTwice() {
        func wait(_ kind: String, _ title: String, _ text: String?) -> PlanWait { PlanWait(kind: kind, sessionId: "s", title: title, text: text, since: Date()) }
        let noted = PlanStep("a", "Choose", .waiting, note: "Two wordings are ready.")
        #expect(wait("step", "Choose", "Two wordings are ready.").lines(step: noted) == ["Two wordings are ready."])
        #expect(wait("step", "Choose", "Pick one").lines(step: noted) == ["Pick one", "Two wordings are ready."])
        #expect(wait("step", "Choose", nil).lines(step: noted) == ["Two wordings are ready."])
        #expect(wait("question", "Codex helper", "Name it?").heading == "Asks you")
        #expect(wait("step", "Choose", nil).heading == "Choose")
    }

    @Test func openIsOfferedOnlyWhereItDoesSomething() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let wait = PlanWait(kind: "step", sessionId: "helper", title: "Choose", since: Date(), goal: "notes", step: "ask")
        func action(_ session: String?) -> PlanWaitAction {
            store.plan.pageAction(of: wait, step: PlanWaitStep(goal: "notes", step: PlanStep("ask", "Choose", .waiting, sessionId: session)))
        }
        #expect(action("helper") == .show(goal: "notes", step: "ask"))
        #expect(action("removed") == .nothing("its agent is gone"))
        store.sessions = []
        #expect(store.plan.pageAction(of: wait, step: nil) == .nothing("its agent is gone"))
    }

    @Test func showingTheChangesGoesToAllAgentsWithoutPickingIt() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        try await Task.sleep(for: .milliseconds(200))
        store.plan.showAllChanges()
        #expect(store.plan.choice == "all" && store.plan.showChanges && store.plan.wanted == "yum")
        // They were on the screen.
        #expect(try await seen(server) { store.route = .inbox } == 1)
    }

    /// A change that arrives while one agent's page is shown was not seen, though All agents was looked at before.
    @Test func aNewChangeOnAnAgentsPageTakesAllAgentsBack() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        try await Task.sleep(for: .milliseconds(200))
        store.plan.choose("all")
        store.plan.choose("yum")
        var plan = Self.busy()
        plan.changes = [try CoreJSON.decoder.decode(PlanChange.self, from: Data(
            #"{"at":"2026-12-25T10:00:00Z","group":"infra","goal":"cluster","step":"asg","title":"Autoscaling policy","from":"running","to":"failed"}"#.utf8))]
        server.state.plan = plan
        server.broadcast(.planChanged)
        #expect(await waitUntil { store.plan.plan?.changes.count == 1 })
        #expect(try await seen(server) { store.route = .inbox } == 0)
    }

    /// What All agents showed came from the connection that is gone.
    @Test func aNewConnectionTakesAllAgentsBack() async throws {
        let (server, store) = try await loaded(picked: "yum"); defer { server.stop(); store.stop() }
        try await Task.sleep(for: .milliseconds(200))
        store.plan.choose("all")
        store.plan.choose("yum")
        await store.plan.connected()
        #expect(try await seen(server) { store.route = .inbox } == 0)
    }
}
