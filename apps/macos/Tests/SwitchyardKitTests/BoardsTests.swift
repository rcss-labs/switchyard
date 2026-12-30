import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The page "Jira boards" (docs/api.md, "Jira boards"), against the fake Core.
@MainActor @Suite(.serialized) struct BoardsTests {
    private func loaded(offered: Bool = true, _ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        if offered { server.state.offerBoards() }
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        if offered {
            #expect(await waitUntil { store.boards.supported })
            store.route = .boards
            await store.boards.load()
        }
        return (server, store)
    }
    private func sent(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func aQuickDoubledDropSendsOnce() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        server.delays["boards.send"] = .milliseconds(200)
        #expect(store.boards.drop(["FIX-1"], on: .send))
        #expect(!store.boards.drop(["FIX-1"], on: .send))
        #expect(await waitUntil { store.boards.sends.map(\.key) == ["FIX-1"] })
        // On its way: it is no longer in its column, and cannot be dropped again.
        #expect(store.boards.current?.columns.flatMap { store.boards.tickets(in: $0) }.contains { $0.key == "FIX-1" } == false)
        #expect(!store.boards.drop(["FIX-1"], on: .send))
        #expect(sent(server, "boards.send") == 1)
    }

    @Test func aDropOnAnotherColumnDoesNothing() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        #expect(!store.boards.drop(["FIX-1"], on: .column))
        // Nor does text that is no ticket of this board.
        #expect(!store.boards.drop(["some other text"], on: .send))
        try await Task.sleep(for: .milliseconds(200))
        #expect(sent(server, "boards.send") == 0)
    }

    @Test func aFailedStepShowsItsReasonAndRetry() async throws {
        let (server, store) = try await loaded {
            $0.putBoardSend(BoardSend(key: "FIX-1", title: "Fix login", step: .move, state: .failed, problem: PROBLEM_CHOOSE_IN_PROGRESS), board: 1)
        }
        defer { server.stop() }
        let send = try #require(store.boards.sends.first)
        #expect(send.problem == PROBLEM_CHOOSE_IN_PROGRESS)
        #expect(send.actions == [.chooseInProgress, .retry, .remove])
        await store.boards.retry("FIX-1")
        #expect(sent(server, "boards.retry") == 1)
        await store.boards.remove("FIX-1")
        #expect(await waitUntil { store.boards.sends.isEmpty })
    }

    @Test func twoBoardsAreSwitched() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        #expect(store.boards.views.map(\.name) == ["Platform board", "Support board"])
        #expect(store.boards.current?.id == 1)
        await store.boards.select(2)
        #expect(store.boards.current?.name == "Support board")
        #expect(sent(server, "boards.refresh") == 1)
    }

    @Test func thePageIsHiddenWithoutTheCapability() async throws {
        let (server, store) = try await loaded(offered: false) { $0.setBoardChoices([JiraBoardChoice(id: 1, name: "Platform board")]) }
        defer { server.stop() }
        try await Task.sleep(for: .milliseconds(200))
        #expect(!store.boards.shown)
        #expect(sent(server, "boards.list") == 0)
    }

    @Test func thePageIsHiddenWithoutAChosenBoard() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        #expect(store.boards.shown)
        var draft = store.settings
        draft.jiraBoards = []
        #expect(await store.saveSettings(draft))
        #expect(!store.boards.shown)
        #expect(server.state.savedSettingsKeys.last == ["jira_boards"])
    }

    @Test func anAgentThatIsThereAlreadyIsOpened() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        let agent = try #require(store.sessions.first?.id)
        server.state.answerBoardSend(with: BoardSend(key: "FIX-1", title: "Fix login", step: .start, state: .started, sessionId: agent))
        await store.boards.send("FIX-1")
        #expect(store.route == .agent(agent))
    }

    @Test func theEventReadsTheBoardAgain() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        server.state.putBoardSend(BoardSend(key: "FIX-1", title: "Fix login", step: .repository, state: .needsYou), board: 1)
        #expect(await waitUntil { store.boards.sends.first?.actions == [.chooseRepository, .remove] })
    }

    @Test func aBoardNeverReadSaysThatItIsBeingRead() async throws {
        let (server, store) = try await loaded { $0.setBoardViews([BoardView(id: 1, name: "Platform board", kind: "")]) }
        defer { server.stop() }
        #expect(store.boards.current?.neverRead == true)
        server.state.setBoardViews([])
        await store.boards.load()
        // Boards are chosen: this is not "choose boards", even before Core has listed one.
        #expect(store.boards.emptyNote == .reading)
        var draft = store.settings
        draft.jiraBoards = []
        #expect(await store.saveSettings(draft))
        #expect(store.boards.emptyNote == .noneChosen)
    }

    @Test func aFailedListIsToldOverTheOlderPicture() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        server.override = { method, _ in method == "boards.list" ? .failure(RPCFailure(-32603, "no answer")) : nil }
        await store.boards.load()
        #expect(store.boards.views.count == 2)
        #expect(store.boards.problems.count == 1)
    }

    @Test func anAgentFromTheInboxReadsTheBoardAgain() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        var agent = Session(id: "from-inbox", name: "FIX-1", agent: .claude, workspaceKind: .folder, path: "/tmp/fix-1")
        agent.sourceItemId = "jira:FIX-1"
        let before = sent(server, "boards.list")
        server.broadcast(.sessionChanged(agent))
        #expect(await waitUntil { sent(server, "boards.list") == before + 1 })
        agent.state = .done
        server.broadcast(.sessionChanged(agent))
        #expect(await waitUntil { sent(server, "boards.list") == before + 2 })
    }

    @Test func aBoardUncheckedAndCheckedAgainKeepsWhatInProgressMeans() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        let board = BoardInfo(id: 1, name: "Platform board", kind: "scrum")
        var chosen = [JiraBoardChoice(id: 1, name: "Platform board", inProgress: "3")]
        store.boards.choose(board, false, in: &chosen)
        #expect(chosen.isEmpty)
        store.boards.choose(board, true, in: &chosen)
        #expect(chosen.first?.inProgress == "3")
    }
}
