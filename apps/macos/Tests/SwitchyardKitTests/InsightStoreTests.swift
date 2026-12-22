import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor
private func loadedStore(_ state: FakeCoreState = .sample(), auth: CountingAuthenticator = CountingAuthenticator(), viewState: (any ViewStateStoring)? = nil) async throws -> (FakeCoreServer, AppStore) {
    let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
    try server.start()
    let store = makeStore(server: server, viewState: viewState, auth: auth)
    store.start()
    #expect(await waitUntil { store.hasLoaded })
    return (server, store)
}

@MainActor @Suite(.serialized) struct ToolFilesModelTests {
    @Test func listsTheFilesAndOpensTheFirst() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles
        await m.load()
        #expect(m.phase == .ready && m.files.count >= 6)
        #expect(m.selectedId == m.files.first?.id)
        #expect(m.current?.content.isEmpty == false && !m.isDirty)
    }

    @Test func editingMarksTheFileUnsavedAndRevertClearsIt() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        m.text += "\nmore"
        #expect(m.isDirty)
        m.revert()
        #expect(!m.isDirty && m.text == m.current?.content)
    }

    @Test func savingAsksForTheAdminUnlockAndWritesTheFile() async throws {
        let auth = CountingAuthenticator()
        let (server, store) = try await loadedStore(auth: auth); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        let id = try #require(m.selectedId)
        m.text = "# new rules\n"
        #expect(await m.save())
        #expect(auth.count == 1)
        #expect(!m.isDirty && server.state.toolFileText(id) == "# new rules\n")
        m.text = "# again\n"
        #expect(await m.save(), "the next save uses the new revision")
    }

    @Test func aCancelledUnlockKeepsTheEditsAndSaysNothingWrong() async throws {
        let auth = CountingAuthenticator(); auth.shouldFail = true
        let (server, store) = try await loadedStore(auth: auth); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        m.text = "changed"
        #expect(await m.save() == false)
        #expect(m.isDirty && m.saveError == nil && !m.conflict)
    }

    @Test func aFileChangedElsewhereIsAConflictAndNothingIsOverwritten() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        let id = try #require(m.selectedId)
        server.state.changeToolFileElsewhere(id, to: "edited in another editor")
        m.text = "my edit"
        #expect(await m.save() == false)
        #expect(m.conflict && m.isDirty)
        #expect(server.state.toolFileText(id) == "edited in another editor")
        m.keepEditing()
        #expect(!m.conflict && m.text == "my edit" && m.isDirty)
    }

    @Test func reloadingAfterAConflictTakesTheFileAsItIsOnDisk() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        let id = try #require(m.selectedId)
        server.state.changeToolFileElsewhere(id, to: "edited in another editor")
        m.text = "my edit"
        _ = await m.save()
        await m.reloadAfterConflict()
        #expect(!m.conflict && !m.isDirty && m.text == "edited in another editor")
        m.text = "second try"
        #expect(await m.save())
    }

    @Test func aRefusedSaveShowsCoresOwnMessageAndKeepsTheEdits() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        await m.select("claude-settings")
        m.text = "{ not json"
        #expect(await m.save() == false)
        #expect(m.saveError?.contains("not valid JSON") == true)
        #expect(m.isDirty && !m.conflict)
        m.text = "{}"
        #expect(await m.save() && m.saveError == nil)
    }

    @Test func theEditorCannotBeEditedWhileAnotherFileIsOpening() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        let other = try #require(m.files.last?.id)
        #expect(m.canEdit)
        server.delays["tool_files.read"] = .milliseconds(800)
        let opening = Task { await m.select(other) }
        #expect(await waitUntil { m.isOpening })
        #expect(!m.canEdit, "text typed now would be replaced by the file that arrives")
        await opening.value
        #expect(m.selectedId == other && m.canEdit && !m.isDirty)
    }

    @Test func leavingWithUnsavedEditsAsksFirst() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        let first = try #require(m.selectedId), other = try #require(m.files.last?.id)
        m.text = "unsaved"
        await m.select(other)
        #expect(m.selectedId == first && m.confirmingLeave, "the edit is not thrown away by a click on another file")
        await m.resolveLeave(.cancel)
        #expect(m.selectedId == first && m.text == "unsaved" && !m.confirmingLeave)
        await m.select(other)
        await m.resolveLeave(.discard)
        #expect(m.selectedId == other && !m.isDirty)
        m.text = "edit two"
        await m.select(first)
        await m.resolveLeave(.save)
        #expect(m.selectedId == first)
        #expect(server.state.toolFileText(other) == "edit two")
    }

    @Test func leavingTheScreenUsesTheSameQuestion() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        var left = 0
        #expect(m.askBeforeLeaving { left += 1 } == true && left == 1, "nothing unsaved: goes at once")
        m.text += "x"
        #expect(m.askBeforeLeaving { left += 1 } == false && left == 1 && m.confirmingLeave)
        await m.resolveLeave(.discard)
        #expect(left == 2)
    }

    @Test func aFailedSaveWhileLeavingStaysOnTheFile() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        await m.select("claude-settings")
        m.text = "{ broken"
        var left = false
        _ = m.askBeforeLeaving { left = true }
        await m.resolveLeave(.save)
        #expect(!left && m.isDirty && m.saveError != nil)
    }

    @Test func aProblemFileIsShownButCannotBeEdited() async throws {
        let state = FakeCoreState.sample(); state.addUnreadableToolFile(id: "claude-agent-broken", problem: "It is not UTF-8 text, so it cannot be shown or changed.")
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        await m.select("claude-agent-broken")
        #expect(m.selectedId == "claude-agent-broken" && !m.canEdit)
        #expect(m.current?.file.problem?.contains("UTF-8") == true)
    }

    @Test func aMissingFileStartsEmptyAndSavingCreatesIt() async throws {
        let state = FakeCoreState.sample(); state.removeToolFile("codex-agents")
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        let m = store.toolFiles; await m.load()
        await m.select("codex-agents")
        #expect(m.current?.file.exists == false && m.text.isEmpty && m.canEdit && !m.isDirty)
        m.text = "# Rules\n"
        #expect(await m.save())
        #expect(server.state.toolFileText("codex-agents") == "# Rules\n" && m.current?.file.exists == true)
    }

    @Test func aCoreWithoutTheMethodsIsNotAnError() async throws {
        let state = FakeCoreState.sample(); state.insightEnabled = false
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        await store.toolFiles.load()
        #expect(store.toolFiles.phase == .unsupported)
    }
}

@MainActor @Suite(.serialized) struct MachineModelTests {
    @Test func loadsTheBoardForThePeriod() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        let board = try #require(store.machine.board)
        #expect(board.graphs.count == 4 && board.rows.count >= 2 && !board.isCollecting)
        #expect(board.rows.first?.name == "PR 212 Review retry logic", "names come from the agents Core listed")
        store.machine.setVisible(true)
        store.machine.period = .day
        #expect(await waitUntil { server.state.lastMachinePeriod == .day })
        store.machine.setVisible(false)
    }

    @Test func aFreshCoreSaysCollectingData() async throws {
        let state = FakeCoreState.sample(); state.machineScenario = .justStarted
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        #expect(store.machine.board?.isCollecting == true)
    }

    @Test func aCoreWithoutTheMethodIsNotAnError() async throws {
        let state = FakeCoreState.sample(); state.insightEnabled = false
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        #expect(store.machine.phase == .unsupported && store.machine.board == nil)
    }

    @Test func pollsWhileVisibleAndStopsWhenHidden() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        store.machine.pollInterval = .milliseconds(40)
        let before = server.state.machineStatusCalls
        store.machine.setVisible(true)
        #expect(await waitUntil { server.state.machineStatusCalls >= before + 3 })
        // Hiding cancels the polling task; once that task has ended it cannot send another request,
        // however fast or slow the machine is. No fixed wait is needed to show it.
        let task = try #require(store.machine.poller)
        store.machine.setVisible(false)
        #expect(task.isCancelled && store.machine.poller == nil, "no request while the screen or window is hidden")
        await task.value
        let stopped = server.state.machineStatusCalls
        await store.machine.refresh()
        #expect(server.state.machineStatusCalls == stopped + 1, "only the explicit refresh sent a request")
    }

    @Test func aFailedPollKeepsTheLastGoodPicture() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        #expect(store.machine.board != nil)
        server.state.insightEnabled = false
        await store.machine.refresh()
        #expect(store.machine.board != nil, "a Core that stops answering does not blank the graphs")
    }

    @Test func choosingASessionMovesTheBlueLine() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        let other = try #require(store.machine.board?.rows.last?.id)
        store.machine.selectedId = other
        #expect(store.machine.board?.selectedId == other)
    }
}

@MainActor @Suite(.serialized) struct UsageModelTests {
    @Test func loadsTheReportForTheChosenPeriod() async throws {
        let (server, store) = try await loadedStore(); defer { store.stop(); server.stop() }
        store.usage.days = 7
        await store.usage.load()
        let r = try #require(store.usage.report)
        #expect(r.days.count == 7 && !r.isEmpty && (r.totalCost ?? 0) > 0)
        #expect(server.state.usageRequests.contains(7))
    }

    @Test func aCoreWithoutTheMethodIsNotAnError() async throws {
        let state = FakeCoreState.sample(); state.insightEnabled = false
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        await store.usage.load()
        #expect(store.usage.phase == .unsupported && store.usage.report == nil)
    }

    @Test func aFreshCoreHasAnEmptyReport() async throws {
        let (server, store) = try await loadedStore(.empty()); defer { store.stop(); server.stop() }
        await store.usage.load()
        #expect(store.usage.report?.isEmpty == true)
    }
}

@MainActor @Suite(.serialized) struct InsightViewStateTests {
    @Test func oldSavedStateWithoutTheNewKeysStillLoads() throws {
        let old = #"{"route":"agent:s2","tabs":{"s2":"plan"},"inboxUnseenOnly":true,"includeDismissed":false,"extensionText":"","sidebarWidth":280}"#
        let state = try JSONDecoder().decode(ViewState.self, from: Data(old.utf8))
        #expect(state.route == "agent:s2" && state.usageDays == nil && state.machinePeriod == nil)
    }

    @Test func usageAndMachineScreensAreRestoredWithTheirChoices() async throws {
        let defaults = freshDefaults()
        let (server, first) = try await loadedStore(viewState: UserDefaultsViewStateStore(defaults: defaults)); defer { server.stop() }
        first.route = .usage
        first.usage.days = 90; first.usage.metric = .tokens; first.usage.grouping = .model
        first.usage.sort = UsageSort(column: .waited, ascending: true)
        first.machine.period = .day
        first.toolsSection = .files
        first.stop()
        let second = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        #expect(second.route == .usage)
        #expect(second.usage.days == 90 && second.usage.metric == .tokens && second.usage.grouping == .model)
        #expect(second.usage.sort == UsageSort(column: .waited, ascending: true))
        #expect(second.machine.period == .day && second.toolsSection == .files)
        second.route = .machine
        let third = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        #expect(third.route == .machine)
    }

    @Test func existingRoutesAreStillRestored() {
        for r in [Route.inbox, .extensions, .hosts, .settings, .usage, .machine, .agent("s4")] { #expect(Route(saved: r.saved) == r) }
    }

    @Test func extensionWarningsAreLoadedAndAnOldCoreHasNone() async throws {
        let state = FakeCoreState.sample(); state.extensionWarnings = ["Codex did not answer, so its plugins were read from its settings. Something may be out of date."]
        let (server, store) = try await loadedStore(state); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.extensionWarnings.count == 1 })
        state.extensionWarningsEnabled = false
        await store.reloadExtensions()
        #expect(store.extensionWarnings.isEmpty)
    }
}

@Suite struct ThemePreferenceTests {
    @Test func defaultsToTheSystemAndRemembersTheChoice() {
        let d = freshDefaults()
        #expect(ThemePreference.load(from: d) == .system)
        ThemePreference.dark.save(to: d)
        #expect(ThemePreference.load(from: d) == .dark)
        d.set("Neon", forKey: ThemePreference.defaultsKey)
        #expect(ThemePreference.load(from: d) == .system, "an unknown value falls back to the system look")
        #expect(ThemePreference.allCases.map(\.rawValue) == ["System", "Light", "Dark"])
    }
}
