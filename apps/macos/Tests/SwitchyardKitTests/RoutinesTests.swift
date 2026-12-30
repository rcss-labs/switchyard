import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Routines" and the saved connections, against the fake Core.
@MainActor @Suite(.serialized) struct RoutinesTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { $0.enableRoutines() }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    /// With the routines and the saved connections read, as the page has them.
    private func shown() async throws -> (FakeCoreServer, AppStore) {
        let (server, store) = try await loaded()
        #expect(await waitUntil { store.routines.supported && store.servers.savedSupported })
        await store.routines.load()
        await store.servers.load(ServersModel.savedOwner)
        return (server, store)
    }

    private func routine(_ store: AppStore, _ name: String) throws -> Routine {
        try #require(store.routines.list.first { $0.name == name })
    }

    private var saved: [AgentServer] {
        [AgentServer(id: "jump", name: "jump", proto: "ssh", address: "jump.example", auth: "own"),
         AgentServer(id: "orders", name: "orders", proto: "postgres", address: "orders.example", auth: "password", through: "jump")]
    }

    // MARK: Hidden without the capability

    @Test func withoutTheCapabilitiesThereIsNoPageAndNothingIsAsked() async throws {
        let (server, store) = try await loaded { _ in }
        defer { store.stop(); server.stop() }
        store.route = .routines
        await store.routines.load()
        await store.servers.load(ServersModel.savedOwner)
        #expect(!store.routines.supported && !store.servers.savedSupported)
        #expect(!SettingsPage.shown(templates: true, disk: true, connections: false).contains(.connections))
        #expect(SettingsPage.shown(templates: true, disk: true, connections: true).contains(.connections))
        #expect(!server.receivedMethods.contains { $0.hasPrefix("routines.") || $0.hasPrefix("saved_servers.") })
    }

    // MARK: Saved connections

    @Test func savedConnectionsUseTheirOwnCallsAndASecretIsOnlySent() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("saved"))
        #expect(view.offeredProtocols == ["ssh"])
        store.servers.add(to: "saved")
        let editor = try #require(store.servers.editor)
        editor.draft.name = "web"; editor.draft.address = "web.example"; editor.draft.secret = "s3cret-value"
        await store.servers.save(editor)
        let params = try #require(server.state.servers.called("saved_servers.save").last)
        #expect(params["secret"]?.stringValue == "s3cret-value" && params["session_id"] == nil)
        #expect(params["server"]?["name"]?.stringValue == "web")
        #expect(editor.draft.secret.isEmpty && store.servers.editor == nil)
        #expect(!String(describing: store.servers.of("saved")).contains("s3cret-value"))
        // Saved and tried.
        let web = try #require(store.servers.of("saved")?.servers.first { $0.name == "web" })
        #expect(server.state.servers.called("saved_servers.try").last?["id"]?.stringValue == web.id)
        store.servers.keyHold = .zero
        let tried = try #require(store.servers.of("saved")?.servers.first { $0.id == web.id })
        let key = try #require(tried.keyToAccept)
        await store.servers.holdKey(web.id, fingerprint: key.fingerprint, of: "saved")
        await store.servers.acceptShown(tried, of: "saved")
        #expect(server.state.servers.called("saved_servers.accept_key").last?["fingerprint"]?.stringValue == key.fingerprint)
        await store.servers.remove(web.id, of: "saved")
        #expect(server.state.servers.called("saved_servers.remove").last?["id"]?.stringValue == web.id)
    }

    @Test func removingAConnectionNamesTheRoutinesThatUseIt() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let used = try #require(store.servers.of("saved")?.servers.first { $0.name == "db1" })
        store.servers.askToRemove(used, of: "saved")
        let question = try #require(store.servers.question?.question)
        #expect(question.message.contains("Nightly check"))
        #expect(question.message.contains("password"))
    }

    @Test func aLentConnectionOfAnAgentCannotBeChangedThere() throws {
        let json = #"{"id":"a","name":"db1","protocol":"ssh","address":"db1.example","auth":"password","has_secret":true,"host_key":{"state":"none"},"state":"new","saved":true}"#
        let server = try CoreJSON.decoder.decode(AgentServer.self, from: Data(json.utf8))
        #expect(server.isLent)
        #expect(server.actions(in: AgentServers(), finished: false) == ServerActions())
    }

    // MARK: The picker

    @Test func thePickerAddsTheServerADatabaseGoesThroughAndSaysSo() {
        var draft = RoutineDraft(agent: .claude)
        draft.toggle("orders", among: saved)
        #expect(Set(draft.connections) == ["jump", "orders"])
        #expect(draft.note(for: "jump", among: saved) == "orders goes through it, so it is chosen too.")
        draft.toggle("jump", among: saved)
        #expect(Set(draft.connections) == ["jump", "orders"])
        draft.toggle("orders", among: saved)
        draft.toggle("jump", among: saved)
        #expect(draft.connections.isEmpty)
    }

    // MARK: The form

    @Test func aOnceInThePastAndConnectionsOnAHostAreRefused() {
        var draft = RoutineDraft(agent: .claude)
        draft.name = "n"; draft.prompt = "p"
        let now = Date()
        #expect(draft.problem(now: now) == nil)
        draft.weekdays = []
        #expect(draft.problem(now: now) != nil)
        draft.repeats = false; draft.once = now.addingTimeInterval(-60)
        #expect(draft.problem(now: now) == "That time has passed.")
        draft.once = now.addingTimeInterval(3600)
        #expect(draft.problem(now: now) == nil)
        draft.host = "buildbox"; draft.connections = ["jump"]
        #expect(draft.problem(now: now) == "With connections a routine runs on this computer.")
    }

    @Test func saveSendsWhatTheFormShows() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.routines.add()
        let editor = try #require(store.routines.editor)
        editor.draft.name = "Morning"; editor.draft.prompt = "Look at the logs"
        editor.draft.weekdays = ["fri", "mon"]; editor.draft.times = ["17:30", "09:00"]
        editor.draft.place = .worktree; editor.draft.repoPath = "~/work/app"; editor.draft.baseBranch = "main"
        await store.routines.save(editor)
        let sent = try #require(server.state.routines.called("routines.save").last?["routine"])
        #expect(sent["id"] == nil && sent["name"]?.stringValue == "Morning" && sent["agent"]?.stringValue == "claude")
        #expect(sent["schedule"] == ["kind": "weekly", "days": ["mon", "fri"], "times": ["09:00", "17:30"]])
        #expect(sent["workspace"] == ["kind": "worktree", "repo_path": "~/work/app", "base_branch": "main"])
        #expect(sent["connections"] == .array([]) && sent["host"] == nil)
        #expect(store.routines.editor == nil)
        #expect(store.routines.list.contains { $0.name == "Morning" })
    }

    @Test func theRowsButtonsSendTheirCalls() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let nightly = try routine(store, "Nightly check")
        await store.routines.enable(nightly.id, false)
        #expect(server.state.routines.called("routines.enable").last == ["id": .string(nightly.id), "on": false])
        #expect(try !routine(store, "Nightly check").isActive)
        await store.routines.runNow(nightly.id)
        #expect(server.state.routines.called("routines.run_now").last == ["id": .string(nightly.id)])
        await store.routines.loadRuns(nightly.id)
        #expect(store.routines.runs(of: nightly.id).first?.byHand == true)
        store.routines.askToDelete(try routine(store, "Nightly check"))
        let question = try #require(store.routines.question)
        #expect(question.message.contains("\(store.settings.scratchRoot)/routines/\(nightly.id)"))
        await store.routines.delete(nightly.id)
        #expect(server.state.routines.called("routines.delete").last == ["id": .string(nightly.id)])
        #expect(!store.routines.list.contains { $0.id == nightly.id })
    }

    // MARK: Proposals

    @Test func aProposalIsNeverShownAsActive() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        var new = try routine(store, "Weekly report")
        #expect(!new.approved && !new.isActive)
        // Whatever Core says of it.
        new.enabled = true; new.nextRun = Date()
        #expect(!new.isActive && new.statusWords(now: Date()) == "Proposed. It does not run until you approve it.")
        #expect(store.routines.proposalCount == 2)
    }

    @Test func aChangeIsComparedWithTheApprovedVersion() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let changed = try routine(store, "Disk space")
        let proposal = try #require(changed.proposal)
        #expect(changed.isActive)
        let rows = RoutineWords.approval(of: proposal.routine, approved: changed.input, names: store.routines.connectionWords)
        let prompt = try #require(rows.first { $0.label == "Prompt" })
        #expect(prompt.before == changed.prompt && prompt.after == proposal.routine.prompt)
        #expect(rows.first { $0.label == "Where" }?.before == nil)
        #expect(rows.map(\.label).contains("Schedule") && rows.map(\.label).contains("Connections"))
    }

    @Test func approveAndRejectSendTheTimeOfTheShownProposalAsItCame() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.routines.hold = .zero
        let shownRow = try routine(store, "Disk space")
        let at = try #require(shownRow.proposal?.at)
        // Not before it was on screen for a moment.
        await store.routines.approve(shownRow)
        #expect(server.state.routines.called("routines.approve").isEmpty)
        await store.routines.holdProposal(shownRow.id, at: at)
        // It changed meanwhile: the old one is refused and the new one shown.
        server.state.routines.change(shownRow.id) { $0.proposal?.at = "2026-12-30T11:00:00.000000007Z"; $0.proposal?.routine.prompt = "Something else" }
        await store.routines.approve(shownRow)
        #expect(server.state.routines.called("routines.approve").last == ["id": .string(shownRow.id), "at": .string(at)])
        let anew = try routine(store, "Disk space")
        #expect(anew.proposal?.routine.prompt == "Something else" && store.routines.problem(of: shownRow.id) != nil)
        #expect(!store.routines.isArmed(anew.id, at: anew.proposal!.at))
        await store.routines.reject(anew)
        #expect(server.state.routines.called("routines.reject").last == ["id": .string(anew.id), "at": "2026-12-30T11:00:00.000000007Z"])
    }

    // MARK: The agent and the events

    @Test func anAgentOfARoutineSaysItsNameAndAChangeIsReadAgain() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let json = #"{"id":"r1","name":"x","agent":"claude","host":"local","workspace_kind":"folder","path":"/tmp/x","state":"running","created_at":"2026-12-30T09:00:00Z","usage":{"input_tokens":0,"output_tokens":0,"cache_read_tokens":0,"cache_write_tokens":0,"estimated_cost_usd":0},"routine":{"id":"a","name":"Nightly check","run_id":"b"}}"#
        #expect(try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8)).routine?.name == "Nightly check")
        let id = try routine(store, "Nightly check").id
        server.state.routines.change(id) { $0.name = "Renamed" }
        server.broadcast(.routinesChanged)
        #expect(await waitUntil { store.routines.list.contains { $0.name == "Renamed" } })
    }

    @Test func aNoticeOfAProposalOpensThePageAtIt() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let kind = try CoreJSON.decoder.decode(NoticeKind.self, from: Data(#""routine_proposed""#.utf8))
        #expect(kind == .routineProposed)
        // The session is the proposing agent's; its name is the proposal's `by`.
        store.take(Session(id: "p1", name: "Count the orders", state: .running))
        store.openFromNotice(kind: kind, sessionId: "p1")
        #expect(store.route == .routines && store.routines.focus == "rt-report")
        // An agent that is gone: the first proposal.
        store.routines.focus = nil
        store.openFromNotice(kind: kind, sessionId: "gone")
        #expect(store.routines.focus == "rt-disk")
    }
}
