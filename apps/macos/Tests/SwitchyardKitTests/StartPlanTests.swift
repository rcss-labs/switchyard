import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Several agents at once (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md, section 11).
@MainActor @Suite(.serialized) struct StartPlanTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private final class Creates: @unchecked Sendable {
        private let lock = NSLock()
        private var all: [JSONValue] = []
        var params: [JSONValue] { lock.withLock { all } }
        func take(_ value: JSONValue) { lock.withLock { all.append(value) } }
    }

    private let repo = "/Users/me/IdeaProjects/infra"

    private func plan(_ store: AppStore, _ ids: [String]) -> StartPlan {
        let plan = store.makeStartPlan(ids)
        for id in ids { plan.setRepo(repo, for: id) }
        return plan
    }

    @Test func checkingBoxesBuildsTheSelectionAndOneLeftIsTheItemShown() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.inboxSelection = "i6"
        store.toggleChecked("i7")
        #expect(store.inboxChecked == ["i7"])
        #expect(store.inboxSelection == "i7")
        store.toggleChecked("i8")
        #expect(store.inboxChecked == ["i7", "i8"])
        store.toggleChecked("i7")
        #expect(store.inboxSelection == "i8")
        // The list's own selection, with Command or Shift.
        store.listSelection = ["i6", "i7", "i8"]
        #expect(store.inboxChecked == ["i6", "i7", "i8"])
        store.listSelection = ["i6"]
        #expect(store.inboxChecked.isEmpty)
        #expect(store.listSelection == ["i6"])
    }

    @Test func aTicketWithAnAgentIsLeftOutUnlessChosen() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = plan(store, ["i1", "i6"])
        #expect(plan.lines.map(\.agentName) == ["DO-4631 Move dev Mongo to DocumentDB", nil])
        #expect(plan.lines.map(\.included) == [false, true])
        #expect(plan.startCount == 1)
        plan.setIncluded(true, for: "i1")
        #expect(plan.startCount == 2)
    }

    @Test func aLineNeedsARepositoryAndGetsABranch() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = store.makeStartPlan(["i6", "i7"])
        #expect(plan.branch(of: "i6") == BranchNaming.suggest(for: try #require(store.sourceItem("i6"))))
        if store.repos.count > 1 { #expect(!plan.canStart) }
        plan.setRepo(repo, for: "i6"); plan.setRepo(repo, for: "i7")
        #expect(plan.canStart)
        plan.setBranch("mine", for: "i6")
        #expect(plan.branch(of: "i6") == "mine")
    }

    @Test func repositoriesAreSuggestedTwoAtATimeAndAChoiceIsKept() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["workspace.suggest": .milliseconds(300)]
        let plan = store.makeStartPlan(["i6", "i7", "i8"])
        plan.setRepo("/chosen", for: "i7")
        let asking = Task { await plan.suggest() }
        try await Task.sleep(for: .milliseconds(150))
        #expect(server.receivedMethods.filter { $0 == "workspace.suggest" }.count == 2)
        #expect(plan.lines.filter(\.looking).count == 2)
        plan.close()
        _ = await asking.value
        #expect(plan.repo(of: "i7") == "/chosen")

        server.delays = [:]
        let second = store.makeStartPlan(["i6", "i7"])
        await second.suggest()
        #expect(second.repo(of: "i6") == repo)
        #expect(second.lines.filter(\.looking).isEmpty)
    }

    @Test func severalStartAtOnceAndOneThatFailsStaysWithItsReason() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let creates = Creates()
        server.override = { method, params in
            guard method == "sessions.create" else { return nil }
            creates.take(params)
            return params["source_item_id"]?.stringValue == "i7" && creates.params.count <= 3
                ? .failure(RPCFailure(CoreError.refusedCode, "The branch is in use.", data: ["reason": "The branch is in use."])) : nil
        }
        let route = store.route
        let plan = plan(store, ["i6", "i7", "i8"])
        server.delays = ["sessions.create": .milliseconds(200)]
        async let first: Void = plan.start()
        try await Task.sleep(for: .milliseconds(50))
        #expect(plan.lines.map { plan.status(of: $0) } == [.starting, .starting, .starting])
        await plan.start()
        await first
        #expect(creates.params.count == 3)
        #expect(plan.status(of: plan.lines[1]) == .failed("The branch is in use."))
        #expect([plan.status(of: plan.lines[0]), plan.status(of: plan.lines[2])] == [.started, .started])
        #expect(plan.startCount == 1)
        #expect(!plan.done)
        // The sheet stays where the owner is.
        #expect(store.route == route)

        await plan.retry("i7")
        #expect(creates.params.count == 4)
        #expect(plan.status(of: plan.lines[1]) == .started)
        #expect(plan.done)
    }

    @Test func anAgentThatFailsWhileBeingSetUpIsRetriedNotStartedAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = plan(store, ["i6"])
        await plan.start()
        let session = try #require(plan.lines[0].sessionId.flatMap { store.session($0) })
        var failed = session
        failed.state = .failed
        failed.failureReason = "git: the folder is not empty"
        server.broadcast(.sessionChanged(failed))
        #expect(await waitUntil { plan.status(of: plan.lines[0]) == .failed("git: the folder is not empty") })
        server.override = { method, _ in method == "sessions.retry" ? .success((try? JSONValue(encoding: session)) ?? .null) : nil }
        await plan.retry("i6")
        #expect(server.receivedMethods.filter { $0 == "sessions.retry" }.count == 1)
        #expect(server.receivedMethods.filter { $0 == "sessions.create" }.count == 1)
    }

    @Test func oneTemplateFillsEveryTicketAndItsOtherBlanksAreAskedOnce() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let creates = Creates()
        server.override = { method, params in if method == "sessions.create" { creates.take(params) }; return nil }
        let plan = plan(store, ["i6", "i7"])
        plan.use(AgentTemplate(id: "t", name: "Fix", agent: .codex, repoPath: "/Users/me/IdeaProjects/ci-tools",
                               branchPattern: "fix/{ticket}", firstPrompt: "Fix {ticket}: {title}. Start in {area}."))
        #expect(plan.blanks == ["area"])
        #expect(plan.repo(of: "i6") == "/Users/me/IdeaProjects/ci-tools")
        #expect(!plan.canStart)
        plan.values["area"] = "the module"
        await plan.start()
        let sent = Dictionary(uniqueKeysWithValues: creates.params.map { ($0["source_item_id"]?.stringValue ?? "", $0) })
        #expect(sent["i6"]?["first_prompt"]?.stringValue == "Fix DO-4755: Add alarm for NAT gateway port exhaustion. Start in the module.")
        #expect(sent["i6"]?["agent"]?.stringValue == "codex")
        #expect(sent["i6"]?["workspace"]?["branch"]?.stringValue == "fix/DO-4755")
        #expect(sent["i7"]?["workspace"]?["repo_path"]?.stringValue == "/Users/me/IdeaProjects/ci-tools")
    }

    @Test func aTicketsOwnValueWinsOverTheTypedOneWhichSaysWhereItIsUsed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let creates = Creates()
        server.override = { method, params in if method == "sessions.create" { creates.take(params) }; return nil }
        // i7 is a pull request and has its own; the Jira ticket i6 has none.
        let plan = plan(store, ["i6", "i7"])
        plan.use(AgentTemplate(id: "t", name: "Review", branchPattern: "review/{ticket}", firstPrompt: "Review {pull request}."))
        #expect(plan.blanks == ["pull request"])
        #expect(plan.use(of: "pull request") == "Used for DO-4755")
        plan.values["pull request"] = "the typed one"
        await plan.start()
        let sent = Dictionary(uniqueKeysWithValues: creates.params.map { ($0["source_item_id"]?.stringValue ?? "", $0) })
        #expect(sent["i6"]?["first_prompt"]?.stringValue == "Review the typed one.")
        let own = try #require(store.sourceItem("i7")?.url)
        #expect(sent["i7"]?["first_prompt"]?.stringValue == "Review \(own).")
    }

    @Test func anExistingFolderTemplateWithoutAFolderAsksForOne() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let creates = Creates()
        server.override = { method, params in if method == "sessions.create" { creates.take(params) }; return nil }
        let plan = plan(store, ["i6"])
        plan.use(AgentTemplate(id: "t", name: "Look", workspace: .folder, firstPrompt: "Look."))
        #expect(plan.needsFolder)
        #expect(!plan.canStart)
        await plan.start()
        #expect(creates.params.isEmpty)
        plan.folder = "/tmp/notes"
        await plan.start()
        #expect(creates.params.first?["workspace"]?["path"]?.stringValue == "/tmp/notes")

        plan.use(AgentTemplate(id: "u", name: "Look", workspace: .folder, repoPath: "/tmp/own", firstPrompt: "Look."))
        // The folder a template names is shown, and the owner may choose another.
        #expect(plan.needsFolder && plan.folder == "/tmp/own")
    }

    @Test(arguments: [WorkspaceKind.scratch, .folder]) func severalTicketsStartWithoutARepository(_ place: WorkspaceKind) async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let creates = Creates()
        server.override = { method, params in if method == "sessions.create" { creates.take(params) }; return nil }
        let plan = store.makeStartPlan(["i6", "i7"])
        plan.place = place
        #expect(!plan.needsRepo)
        if place == .folder {
            #expect(!plan.canStart)
            plan.folder = "/tmp/notes"
        }
        #expect(plan.canStart)
        await plan.start()
        #expect(Set(creates.params.compactMap { $0["source_item_id"]?.stringValue }) == ["i6", "i7"])
        for sent in creates.params {
            #expect(sent["workspace"]?["kind"]?.stringValue == place.rawValue)
            #expect(sent["workspace"]?["path"]?.stringValue == (place == .folder ? "/tmp/notes" : nil))
            #expect(sent["workspace"]?["repo_path"] == nil)
        }
    }

    @Test func aTemplateSetsThePlaceAndTheOwnerMayChangeIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = plan(store, ["i6"])
        #expect(plan.place == .worktree)
        plan.use(AgentTemplate(id: "t", name: "Think", workspace: .scratch, firstPrompt: "Think."))
        #expect(plan.place == .scratch)
        plan.place = .worktree
        #expect(plan.needsRepo && plan.canStart)
        #expect(plan.repo(of: "i6") == repo)
        plan.use(nil)
        #expect(plan.place == .worktree)
    }

    @Test func aTemplatesFolderIsNoRepository() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = plan(store, ["i6"])
        plan.use(AgentTemplate(id: "t", name: "Look", workspace: .folder, repoPath: "/tmp/own", firstPrompt: "Look."))
        plan.place = .worktree
        #expect(plan.repo(of: "i6") == repo)
    }

    @Test func comingBackToRepositoriesAsksOnlyForWhatIsMissing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = store.makeStartPlan(["i6", "i7"])
        await plan.suggest()
        let asked = server.receivedMethods.filter { $0 == "workspace.suggest" }.count
        #expect(plan.repo(of: "i6") == repo)
        plan.place = .scratch
        plan.place = .worktree
        await plan.suggest()
        #expect(server.receivedMethods.filter { $0 == "workspace.suggest" }.count < asked * 2)
    }

    @Test func aStartedTicketHasItsAgentAtOnceAndIsNoLongerPicked() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.listSelection = ["i6", "i7"]
        let plan = plan(store, ["i6", "i7"])
        await plan.start()
        #expect(plan.done)
        #expect(store.inboxChecked.isEmpty)
        #expect(store.sourceItem("i6")?.sessionId == plan.lines[0].sessionId)
        // Asking again says that there is an agent.
        let again = store.makeStartPlan(["i6", "i7"])
        #expect(again.lines.map(\.included) == [false, false])
    }

    @Test func anAgentThatAppearedAfterAnUnclearStartIsTakenNotStartedAgain() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(100), requestTimeout: .milliseconds(400)))
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let plan = plan(store, ["i6"])
        server.delays = ["sessions.create": .milliseconds(900)]
        await plan.start()
        guard case .failed = plan.status(of: plan.lines[0]) else { Issue.record("expected an unclear start"); return }
        #expect(await waitUntil { store.sessions.contains { $0.sourceItemId == "i6" } })
        server.delays = [:]
        await plan.retry("i6")
        #expect(server.receivedMethods.filter { $0 == "sessions.create" }.count == 1)
        #expect(plan.status(of: plan.lines[0]) == .started)
        #expect(plan.done)
    }

    @Test func aComputerThatIsGoneIsStillNamed() {
        let hosts = [AgentHost(name: "buildbox", sshTarget: "me@buildbox", status: .connected)]
        #expect(AgentHost.choices(hosts, including: "old") == [localHostName, "buildbox", "old"])
        #expect(AgentHost.choices(hosts, including: "buildbox") == [localHostName, "buildbox"])
        #expect(AgentHost.label("old", among: hosts) == "old (not found)")
        #expect(AgentHost.label("buildbox", among: hosts) == "buildbox")
        #expect(AgentHost.label(localHostName, among: hosts) == "This Mac")
    }
}
