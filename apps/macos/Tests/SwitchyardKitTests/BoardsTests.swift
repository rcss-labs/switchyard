import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The page "Jira boards" (docs/api.md, "Jira boards"), against the fake Core.
@MainActor @Suite(.serialized) struct BoardsTests {
    private func loaded(offered: Bool = true, viewState: (any ViewStateStoring)? = nil, _ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        if offered { server.state.offerBoards() }
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server, viewState: viewState)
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

    @Test func textThatIsNoTicketOfThisBoardIsNotSent() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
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

    // MARK: The assignee filter

    private func shownKeys(_ store: AppStore) -> [String] {
        (store.boards.current?.columns ?? []).flatMap { store.boards.tickets(in: $0) }.map(\.key)
    }
    private func board(_ tickets: [(String, String?, String?)], id: UInt64 = 1, me: String? = nil, sends: [BoardSend] = []) -> BoardView {
        BoardView(id: id, name: "Platform board", kind: "scrum", columns: [BoardColumn(name: "To Do", statusIds: ["1"], tickets: tickets.map {
            BoardTicket(key: $0.0, title: $0.0, url: "https://example.com/browse/\($0.0)", status: "To Do", typeLabel: "Task",
                        assignee: $0.1, assigneeId: $0.2)
        })], sends: sends, readAt: Date(), me: me)
    }

    @Test func thePeopleAreListedByNameAndOneIsShown() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        #expect(store.boards.assigneeOptions.map(\.title) == ["Everyone", "Assigned to me", "Unassigned", "al Example", "Bo Example"])
        #expect(store.boards.assignee == .everyone)
        #expect(store.boards.shownNote == nil)
        store.boards.chooseAssignee(.person(id: "account-bo", name: "Bo Example"))
        #expect(shownKeys(store) == ["FIX-1"])
        #expect(store.boards.current?.columns.map { store.boards.tickets(in: $0).count } == [1, 0])
        #expect(store.boards.shownNote == "Showing 1 of 3 tickets")
        #expect(store.boards.assigneeTitle == "Bo Example")
    }

    @Test func twoPeopleWithOneNameAreToldApartByTheirAccounts() async throws {
        let (server, store) = try await loaded {
            $0.setBoardViews([board([("FIX-1", "Bo Example", "a"), ("FIX-2", "Bo Example", "b"), ("FIX-3", "Bo Example", nil), ("FIX-4", "Bo Example", "a")])])
        }
        defer { server.stop() }
        let people = store.boards.assigneeOptions.filter { $0.title == "Bo Example" }.map(\.choice)
        try #require(people.count == 3)
        var shown: [[String]] = []
        for person in people {
            store.boards.chooseAssignee(person)
            #expect(store.boards.assignee == person)
            shown.append(shownKeys(store))
        }
        #expect(shown.sorted { $0[0] < $1[0] } == [["FIX-1", "FIX-4"], ["FIX-2"], ["FIX-3"]])
    }

    @Test func unassignedAndAssignedToMeAreShown() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        store.boards.chooseAssignee(.unassigned)
        #expect(shownKeys(store) == ["FIX-3"])
        store.boards.chooseAssignee(.me)
        #expect(shownKeys(store) == ["FIX-2"])
        #expect(store.boards.shownNote == "Showing 1 of 3 tickets")
    }

    @Test func withoutMeEverythingIsShownAndTheChoiceIsKept() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        store.boards.chooseAssignee(.me)
        let tickets: [(String, String?, String?)] = [("FIX-1", "Bo Example", "account-bo"), ("FIX-2", "al Example", "account-al")]
        server.state.setBoardViews([board(tickets)])
        await store.boards.load()
        #expect(!store.boards.assigneeOptions.contains { $0.choice == .me })
        #expect(store.boards.assignee == .everyone)
        #expect(shownKeys(store) == ["FIX-1", "FIX-2"])
        #expect(store.boards.shownNote == nil)
        server.state.setBoardViews([board(tickets, me: "account-al")])
        await store.boards.load()
        #expect(store.boards.assignee == .me)
        #expect(shownKeys(store) == ["FIX-2"])
    }

    @Test func aChosenPersonWithoutATicketStaysChosen() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        let bo = BoardAssignee.person(id: "account-bo", name: "Bo Example")
        store.boards.chooseAssignee(bo)
        server.state.setBoardViews([board([("FIX-2", "al Example", "account-al"), ("FIX-5", "Cy Example", "account-cy")])])
        await store.boards.load()
        #expect(store.boards.assignee == bo)
        #expect(store.boards.assigneeOptions.map(\.title) == ["Everyone", "Unassigned", "al Example", "Bo Example", "Cy Example"])
        #expect(shownKeys(store).isEmpty)
        #expect(store.boards.shownNote == "Showing 0 of 2 tickets")
    }

    @Test func eachBoardKeepsItsChoiceAcrossARestartARefreshAndAnEvent() async throws {
        let defaults = freshDefaults()
        let bo = BoardAssignee.person(id: "account-bo", name: "Bo Example")
        let (server, store) = try await loaded(viewState: UserDefaultsViewStateStore(defaults: defaults))
        defer { server.stop() }
        store.boards.chooseAssignee(bo)
        await store.boards.select(2)
        #expect(store.boards.assignee == .everyone)
        store.boards.chooseAssignee(.unassigned)
        await store.boards.select(1)
        await store.boards.refresh()
        server.state.putBoardSend(BoardSend(key: "FIX-2", title: "Rotate keys", step: .repository, state: .needsYou), board: 1)
        #expect(await waitUntil { !store.boards.sends.isEmpty })
        #expect(store.boards.assignee == bo)
        store.stop()

        let (second, again) = try await loaded(viewState: UserDefaultsViewStateStore(defaults: defaults))
        defer { second.stop() }
        #expect(again.boards.assignee == bo)
        await again.boards.select(2)
        #expect(again.boards.assignee == .unassigned)
        again.boards.chooseAssignee(.everyone)
        again.stop()
        #expect(UserDefaultsViewStateStore(defaults: defaults).load()?.boardAssignees?.keys.sorted() == ["1"])
    }

    @Test func theColumnSendToAgentIsNotFilteredAndAShownTicketIsSent() async throws {
        let (server, store) = try await loaded {
            $0.putBoardSend(BoardSend(key: "FIX-2", title: "Rotate keys", step: .repository, state: .needsYou), board: 1)
        }
        defer { server.stop() }
        store.boards.chooseAssignee(.unassigned)
        #expect(store.boards.sends.map(\.key) == ["FIX-2"])
        // FIX-2 is on its way, so it is in no column and in no count.
        #expect(store.boards.shownNote == "Showing 1 of 2 tickets")
        #expect(store.boards.drop(["FIX-3"], on: .send))
        #expect(await waitUntil { store.boards.sends.map(\.key) == ["FIX-2", "FIX-3"] })
    }

    @Test func aTicketHiddenWhileItIsDraggedIsStillSent() async throws {
        let (server, store) = try await loaded()
        defer { server.stop() }
        store.boards.chooseAssignee(.unassigned)
        #expect(store.boards.drop(["FIX-1"], on: .send))
        #expect(await waitUntil { sent(server, "boards.send") == 1 })
    }

    @Test func aLongNameIsCutInTheList() async throws {
        let name = String(repeating: "n", count: 200)
        let (server, store) = try await loaded { $0.setBoardViews([board([("FIX-1", name, "a")])]) }
        defer { server.stop() }
        let option = try #require(store.boards.assigneeOptions.last)
        #expect(option.title == String(repeating: "n", count: 39) + "…")
        store.boards.chooseAssignee(option.choice)
        #expect(shownKeys(store) == ["FIX-1"])
    }

    // MARK: Moving a ticket to another column

    private static let done = ["5", "6"]
    private static let choices = [BoardStatus(id: "5", name: "Released"), BoardStatus(id: "6", name: "Dropped")]

    /// To Do (FIX-1 of Bo, FIX-2 of al), In Progress (FIX-3), Done with two statuses, and a column without any.
    private func movable(moves: Bool = true, _ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        try await loaded {
            $0.offerBoards(moves: moves)
            var views = $0.boardViews
            views[0].columns += [BoardColumn(name: "Done", statusIds: Self.done, tickets: []), BoardColumn(name: "Parked", statusIds: [], tickets: [])]
            $0.setBoardViews(views)
            setUp($0)
        }
    }
    /// The keys of each column, as they are shown.
    private func columns(_ store: AppStore) -> [[String]] {
        (store.boards.current?.columns ?? []).map { store.boards.tickets(in: $0).map(\.key) }
    }
    private func dragged(_ key: String, to statusIds: [String], _ store: AppStore) -> Bool {
        store.boards.startDrag(key)
        return store.boards.drop([key], on: .column(statusIds))
    }
    private func move(_ key: String, _ to: [String], board: UInt64 = 1) -> FakeBoards.ReceivedMove { .init(board: board, key: key, to: to) }

    @Test func aDropOnAnotherColumnMovesTheTicketOnce() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        server.delays["boards.move"] = .milliseconds(300)
        store.boards.startDrag("FIX-1")
        #expect(store.boards.takes(.column(Self.done)))
        #expect(store.boards.drop(["FIX-1"], on: .column(Self.done)))
        // Shown there at once, and not taken a second time.
        #expect(columns(store) == [["FIX-2"], ["FIX-3"], ["FIX-1"], []])
        #expect(store.boards.isMoving("FIX-1"))
        #expect(!dragged("FIX-1", to: ["3"], store))
        #expect(!store.boards.drop(["FIX-1"], on: .send))
        #expect(await waitUntil { !store.boards.isMoving("FIX-1") })
        #expect(columns(store) == [["FIX-2"], ["FIX-3"], ["FIX-1"], []])
        #expect(server.state.receivedBoardMoves == [move("FIX-1", Self.done)])
        #expect(sent(server, "boards.send") == 0)
        #expect(store.toast == nil)
    }

    @Test func aDropThatFitsNoColumnCallsNothing() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        store.boards.startDrag("FIX-1")
        #expect(!store.boards.takes(.column(["1"])))
        #expect(!store.boards.drop(["FIX-1"], on: .column(["1"])), "its own column")
        #expect(!dragged("FIX-1", to: [], store), "a column without statuses")
        #expect(!dragged("some other text", to: ["3"], store))
        store.boards.startDrag("FIX-1")
        #expect(!store.boards.drop(["FIX-2"], on: .column(["3"])), "a text that is not the dragged ticket")
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.state.receivedBoardMoves.isEmpty)
        #expect(columns(store) == [["FIX-1", "FIX-2"], ["FIX-3"], [], []])
    }

    @Test func aTicketDraggedOnAnotherBoardIsRefused() async throws {
        let (server, store) = try await movable {
            // The second board has the same ticket.
            var views = $0.boardViews
            views[1].columns = views[0].columns
            $0.setBoardViews(views)
        }
        defer { server.stop() }
        store.boards.startDrag("FIX-1")
        await store.boards.select(2)
        #expect(!store.boards.takes(.column(["3"])))
        #expect(!store.boards.drop(["FIX-1"], on: .column(["3"])))
        #expect(dragged("FIX-1", to: ["3"], store))
        #expect(await waitUntil { server.state.receivedBoardMoves == [move("FIX-1", ["3"], board: 2)] })
    }

    @Test func theOwnerChoosesTheStatus() async throws {
        let (server, store) = try await movable { $0.answerBoardMoves(choose: Self.choices) }
        defer { server.stop() }
        #expect(dragged("FIX-1", to: Self.done, store))
        #expect(await waitUntil { store.boards.question != nil })
        let question = try #require(store.boards.question)
        #expect(question.title == "Move FIX-1 to:")
        #expect(question.choose.map(\.name) == ["Released", "Dropped"])
        #expect(columns(store)[2] == ["FIX-1"] && store.boards.isMoving("FIX-1"))
        store.boards.answer(question, with: question.choose[1])
        #expect(store.boards.question == nil)
        // A second press on the closing sheet.
        store.boards.answer(question, with: question.choose[0])
        #expect(await waitUntil { !store.boards.isMoving("FIX-1") })
        #expect(server.state.receivedBoardMoves == [move("FIX-1", Self.done), move("FIX-1", ["6"])])
        #expect(columns(store)[2] == ["FIX-1"])
    }

    @Test func cancelPutsTheTicketBackAndTheNextQuestionFollows() async throws {
        let (server, store) = try await movable { $0.answerBoardMoves(choose: Self.choices) }
        defer { server.stop() }
        #expect(dragged("FIX-1", to: Self.done, store))
        #expect(await waitUntil { store.boards.question?.title == "Move FIX-1 to:" })
        #expect(dragged("FIX-2", to: Self.done, store))
        #expect(await waitUntil { server.state.receivedBoardMoves.count == 2 })
        store.boards.answer(try #require(store.boards.question), with: nil)
        #expect(await waitUntil { store.boards.question?.title == "Move FIX-2 to:" })
        #expect(columns(store) == [["FIX-1"], ["FIX-3"], ["FIX-2"], []])
        store.boards.answer(try #require(store.boards.question), with: nil)
        #expect(columns(store) == [["FIX-1", "FIX-2"], ["FIX-3"], [], []])
        #expect(store.boards.busy.isEmpty)
        #expect(server.state.receivedBoardMoves.count == 2)
    }

    @Test func aRefusedMovePutsTheTicketBackWithTheSentence() async throws {
        let (server, store) = try await movable { $0.answerBoardMoves(refusal: "FIX-1 cannot go from To Do to Done.") }
        defer { server.stop() }
        #expect(dragged("FIX-1", to: Self.done, store))
        #expect(await waitUntil { store.toast != nil })
        #expect(store.toast?.message == "FIX-1 cannot go from To Do to Done.")
        #expect(store.toast?.isError == true)
        #expect(columns(store) == [["FIX-1", "FIX-2"], ["FIX-3"], [], []])
        #expect(store.boards.busy.isEmpty)
    }

    @Test func aLostConnectionPutsTheTicketBack() async throws {
        let (server, store) = try await movable()
        server.delays["boards.move"] = .seconds(20)
        #expect(dragged("FIX-1", to: ["3"], store))
        #expect(await waitUntil { sent(server, "boards.move") == 1 })
        server.stop()
        #expect(await waitUntil { !store.boards.isMoving("FIX-1") })
        #expect(columns(store) == [["FIX-1", "FIX-2"], ["FIX-3"], [], []])
        #expect(store.toast?.isError == true)
    }

    @Test func aMoveMayTakeLongerThanOtherCalls() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        server.delays["boards.move"] = fastPolicy.requestTimeout + .milliseconds(500)
        #expect(dragged("FIX-1", to: ["3"], store))
        #expect(await waitUntil(timeout: fastPolicy.requestTimeout + .seconds(5)) { !store.boards.isMoving("FIX-1") })
        #expect(store.toast == nil)
        #expect(columns(store)[1].contains("FIX-1"))
    }

    @Test func anUpdateMeanwhileNeitherMovesItBackNorShowsItTwice() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        server.delays["boards.move"] = .milliseconds(600)
        #expect(dragged("FIX-1", to: ["3"], store))
        // Still in its old column for Core.
        await store.boards.load()
        #expect(columns(store) == [["FIX-2"], ["FIX-1", "FIX-3"], [], []])
        // Core shows it in the new one before it answers.
        var views = server.state.boardViews
        let ticket = views[0].columns[0].tickets.removeFirst()
        views[0].columns[1].tickets.append(ticket)
        server.state.setBoardViews(views)
        await store.boards.load()
        #expect(store.boards.isMoving("FIX-1"))
        #expect(columns(store) == [["FIX-2"], ["FIX-3", "FIX-1"], [], []])
        #expect(await waitUntil { !store.boards.isMoving("FIX-1") })
        #expect(columns(store) == [["FIX-2"], ["FIX-3", "FIX-1"], [], []])
    }

    @Test func aMovedTicketStaysWhenTheListAfterItIsNotAnswered() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        server.override = { method, _ in method == "boards.list" ? .failure(RPCFailure(-32603, "no answer")) : nil }
        #expect(dragged("FIX-1", to: ["3"], store))
        #expect(await waitUntil { !store.boards.isMoving("FIX-1") && !store.boards.problems.isEmpty })
        #expect(columns(store)[0] == ["FIX-2"])
        #expect(columns(store)[1].contains("FIX-1"))
    }

    @Test func twoTicketsMoveAtOnceAndTheFilterStays() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        server.delays["boards.move"] = .milliseconds(300)
        store.boards.chooseAssignee(.person(id: "account-bo", name: "Bo Example"))
        #expect(dragged("FIX-1", to: ["3"], store))
        #expect(store.boards.move("FIX-2", to: Self.done))
        #expect(columns(store) == [[], ["FIX-1"], [], []])
        #expect(store.boards.shownNote == "Showing 1 of 3 tickets")
        store.boards.chooseAssignee(.everyone)
        #expect(columns(store) == [[], ["FIX-1", "FIX-3"], ["FIX-2"], []])
        #expect(await waitUntil { store.boards.busy.isEmpty })
        #expect(server.state.receivedBoardMoves.count == 2)
        #expect(columns(store).map { $0.sorted() } == [[], ["FIX-1", "FIX-3"], ["FIX-2"], []])
    }

    @Test func theMenuHasTheOtherColumnsThatTakeATicket() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        let all = try #require(store.boards.current?.columns)
        #expect(store.boards.moveTargets(from: all[0]).map(\.name) == ["In Progress", "Done"])
        #expect(store.boards.moveTargets(from: all[1]).map(\.name) == ["To Do", "Done"])
        #expect(store.boards.move("FIX-3", to: ["1"]))
        #expect(await waitUntil { server.state.receivedBoardMoves == [move("FIX-3", ["1"])] })
    }

    @Test func withoutTheCapabilityNothingMovesAndATicketIsStillSent() async throws {
        let (server, store) = try await movable(moves: false)
        defer { server.stop() }
        #expect(!store.boards.movesSupported)
        #expect(store.boards.moveTargets(from: try #require(store.boards.current?.columns[0])).isEmpty)
        #expect(!dragged("FIX-1", to: ["3"], store))
        #expect(!store.boards.move("FIX-1", to: ["3"]))
        store.boards.startDrag("FIX-1")
        #expect(!store.boards.takes(.column(["3"])))
        #expect(store.boards.takes(.send))
        #expect(store.boards.drop(["FIX-1"], on: .send))
        #expect(await waitUntil { store.boards.sends.map(\.key) == ["FIX-1"] })
        // On its way to an agent: no column takes it.
        #expect(!store.boards.move("FIX-1", to: ["3"]))
        #expect(sent(server, "boards.move") == 0)
    }

    @Test func aTicketOnItsWayToAnAgentIsNotMoved() async throws {
        let (server, store) = try await movable()
        defer { server.stop() }
        store.boards.startDrag("FIX-1")
        #expect(store.boards.takes(.send))
        #expect(store.boards.drop(["FIX-1"], on: .send))
        #expect(!dragged("FIX-1", to: ["3"], store))
        #expect(await waitUntil { store.boards.sends.map(\.key) == ["FIX-1"] && store.boards.busy.isEmpty })
        #expect(!dragged("FIX-1", to: ["3"], store))
        #expect(sent(server, "boards.move") == 0)
    }

    @Test func aBoardOfAnOlderCoreStillDecodes() throws {
        let ticket = #"{"key":"FIX-1","title":"t","url":"https://example.com/1","status":"To Do","type_label":"Task","assignee":"Bo Example"}"#
        func decode(_ me: String, _ extra: String) throws -> BoardView {
            let json = #"{"id":1,"name":"b","kind":"scrum",\#(me)"columns":[{"name":"c","status_ids":[],"tickets":[\#(ticket.dropLast())\#(extra)}]}],"sends":[],"more":false}"#
            return try CoreJSON.decoder.decode(BoardView.self, from: Data(json.utf8))
        }
        let old = try decode("", "")
        #expect(old.me == nil && old.columns[0].tickets[0].assigneeId == nil)
        let new = try decode(#""me":"a","#, #","assignee_id":"a""#)
        #expect(new.me == "a" && new.columns[0].tickets[0].assigneeId == "a")
    }
}
