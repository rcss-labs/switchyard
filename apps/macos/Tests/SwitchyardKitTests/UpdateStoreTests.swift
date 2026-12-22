import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

final class MemoryRelaunchRecord: UpdateRelaunchRecording, @unchecked Sendable {
    private let lock = NSLock()
    private var version: String?
    init(_ version: String? = nil) { self.version = version }
    func lastRelaunchedVersion() -> String? { lock.withLock { version } }
    func recordRelaunch(version: String) { lock.withLock { self.version = version } }
}

@MainActor
private func makeUpdateStore(server: FakeCoreServer, appVersion: String? = "0.1.0", record: MemoryRelaunchRecord = MemoryRelaunchRecord(),
                             notifier: RecordingNotifier = RecordingNotifier(), grace: Duration = .seconds(90)) -> AppStore {
    let client = CoreClient(socketPath: server.socketPath, policy: fastPolicy)
    return AppStore(client: client, authenticator: CountingAuthenticator(), notifier: notifier, appVersion: appVersion, relaunchRecord: record, restartGrace: grace)
}

@MainActor @Suite(.serialized) struct UpdateStoreTests {
    private func started(_ configure: (FakeCoreServer) -> Void = { _ in }, appVersion: String? = "0.1.0", record: MemoryRelaunchRecord = MemoryRelaunchRecord(),
                         notifier: RecordingNotifier = RecordingNotifier(), grace: Duration = .seconds(90)) throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.updateStepDelay = .milliseconds(60)
        configure(server)
        // Nobody works, so an update or a restart asks nothing, unless a test wants the question.
        server.state.finishTheWork()
        try server.start()
        let store = makeUpdateStore(server: server, appVersion: appVersion, record: record, notifier: notifier, grace: grace)
        store.start()
        return (server, store)
    }

    @Test func loadsTheStatusOnConnect() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded && store.updateStatus != nil })
        #expect(store.updatesSupported == true)
        #expect(store.updatePresentation.kind == .available)
        #expect(store.updateStatus?.available?.version == "0.2.0")
    }

    @Test func anOlderCoreHidesEveryUpdateWithoutAnError() async throws {
        let (server, store) = try started { $0.state.updatesEnabled = false }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.updatesSupported == false)
        #expect(store.updatePresentation.kind == .none)
        #expect(store.toast == nil)
        await store.checkForUpdates()
        #expect(store.toast == nil)
    }

    @Test func followsUpdateChangedEvents() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.updateStatus != nil })
        server.state.setUpdateStatus(UpdateStatus(currentVersion: "0.1.0", phase: .downloading, available: server.state.updateStatus.available, progress: 55))
        #expect(await waitUntil { store.updatePresentation.kind == .downloading && store.updatePresentation.percent == 55 })
    }

    @Test func laterHidesTheBannerAndANewerVersionBringsItBack() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.updatePresentation.kind == .available })
        store.dismissUpdate()
        #expect(store.updatePresentation.kind == .none)
        #expect(store.updatePresentation.settingsSummary == "Switchyard 0.2.0 is available.")
        server.state.setUpdateStatus(UpdateStatus(currentVersion: "0.1.0", available: AvailableUpdate(version: "0.2.1")))
        #expect(await waitUntil { store.updatePresentation.kind == .available })
    }

    @Test func updateNowDownloadsInstallsThenRelaunchesOnceAfterTheReconnect() async throws {
        let record = MemoryRelaunchRecord()
        let (server, store) = try started(record: record); defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.updatePresentation.kind == .available })

        var seen: [UpdatePresentation.Kind] = []
        let watcher = Task { @MainActor in
            while !Task.isCancelled { let k = store.updatePresentation.kind; if seen.last != k { seen.append(k) }; try? await Task.sleep(for: .milliseconds(5)) }
        }
        await store.installUpdate()
        #expect(await waitUntil(timeout: .seconds(10)) { relaunches == 1 })
        watcher.cancel()
        #expect(seen.contains(.downloading) && seen.contains(.installing))
        #expect(record.lastRelaunchedVersion() == "0.2.0")
        #expect(store.updateStatus?.currentVersion == "0.2.0")
        try? await Task.sleep(for: .milliseconds(400))
        #expect(relaunches == 1)
        #expect(server.receivedMethods.contains("updates.install"))
    }

    @Test func neverRelaunchesTwiceForTheSameVersion() async throws {
        let record = MemoryRelaunchRecord("0.2.0")
        let (server, store) = try started(record: record); defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.updatePresentation.kind == .available })
        await store.installUpdate()
        #expect(await waitUntil(timeout: .seconds(10)) { store.updatePresentation.kind == .updated })
        try? await Task.sleep(for: .milliseconds(300))
        #expect(relaunches == 0)
        #expect(store.updatePresentation.title == "Switchyard was updated to 0.2.0")
    }

    @Test func aCoreUpdatedByAnotherClientOffersARestartInsteadOfRelaunching() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.hasLoaded && store.connection == .connected })
        server.state.setCurrentVersion("0.2.0")
        server.dropClients()
        #expect(await waitUntil { store.updatePresentation.kind == .updated })
        #expect(relaunches == 0)
        store.restartApp()
        #expect(relaunches == 1)
    }

    @Test func aRestartingAppLeavesTheAgentsToTheNewOneUnlessItStaysAfterAll() async throws {
        let (server, store) = try started { $0.state.enableDirectTerminals() }; defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        await store.installUpdate()
        #expect(await waitUntil(timeout: .seconds(10)) { relaunches == 1 })
        let registered = server.state.registeredClients.count
        store.open(agent: "s1")
        store.restartApp()
        try? await Task.sleep(for: .milliseconds(400))
        #expect(server.state.registeredClients.count == registered)
        #expect(relaunches == 1)
        var opened: [String] = []
        store.startTerminal = { opened.append($0) }
        store.wakeTerminal("s1")
        #expect(opened.isEmpty, "Start of a sleeping agent belongs to the new app, too")
        // The new version could not be started, or the owner keeps editing.
        store.restartDidNotHappen()
        #expect(await waitUntil { server.state.registeredClients.count == registered + 1 })
        #expect(store.updatePresentation.kind == .updated, "the restart is offered again")
    }

    @Test func updateNowLeavesItToCoreToStopTheAgentsAfterTheDownload() async throws {
        let (server, store) = try started { $0.state.enableDirectTerminals() }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        await store.installUpdate()
        #expect(server.state.installsStopAgents == [true])
        #expect(server.state.stopAllReasons.isEmpty)
    }

    @Test func aRefusedInstallSaysWhatCoreSaid() async throws {
        let reason = "version 0.2.0 is not on offer any more; check for updates again"
        let (server, store) = try started {
            $0.override = { method, _ in method == "updates.install" ? .failure(RPCFailure(CoreError.conflictCode, reason)) : nil }
        }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.updatePresentation.kind == .available })
        await store.installUpdate()
        #expect(store.toast?.message == "The update was not installed: \(reason)")
        #expect(store.toast?.isError == true)
    }

    @Test func aRestartAsksOnceBeforeItStopsWorkingAgents() async throws {
        let (server, store) = try started { $0.state.enableDirectTerminals() }; defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.hasLoaded && store.directTerminal })
        server.state.setCurrentVersion("0.2.0")
        server.dropClients()
        #expect(await waitUntil { store.updatePresentation.kind == .updated })
        var working = try #require(store.session("d1")); working.state = .running
        store.apply(.sessionChanged(working))
        store.restartApp()
        #expect(await waitUntil { store.pendingStop != nil })
        #expect(relaunches == 0)
        store.pendingStop?.resolve(.button(0))
        #expect(await waitUntil { store.pendingStop == nil })
        #expect(relaunches == 0)
        store.restartApp()
        #expect(await waitUntil { store.pendingStop != nil })
        store.pendingStop?.resolve(.button(1))
        #expect(await waitUntil { relaunches == 1 })
    }

    @Test func aMatchingAppAndCoreShowNothingExtra() async throws {
        let (server, store) = try started(appVersion: "0.1.0"); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.updatePresentation.kind == .available)
        let (server2, store2) = try started(appVersion: nil); defer { store2.stop(); server2.stop() }
        store2.relaunchHandler = { Issue.record("relaunched") }
        server2.state.setCurrentVersion("0.9.0")
        server2.dropClients()
        #expect(await waitUntil { store2.hasLoaded })
        try? await Task.sleep(for: .milliseconds(300))
        #expect(store2.updatePresentation.kind != .updated)
    }

    @Test func aCancelledInstallShowsTheErrorAndTryAgainWorks() async throws {
        let (server, store) = try started { $0.state.setUpdateScenario(.cancelsOnInstall) }; defer { store.stop(); server.stop() }
        var relaunches = 0
        store.relaunchHandler = { relaunches += 1 }
        #expect(await waitUntil { store.updatePresentation.kind == .available })
        await store.installUpdate()
        #expect(await waitUntil(timeout: .seconds(10)) { store.updatePresentation.kind == .failed })
        #expect(store.updatePresentation.detail?.contains("password") == true)
        #expect(store.updateStatus?.available?.version == "0.2.0")
        await store.installUpdate()
        #expect(await waitUntil(timeout: .seconds(10)) { server.receivedMethods.filter { $0 == "updates.install" }.count == 2 && store.updatePresentation.kind == .failed })
        #expect(relaunches == 0)
    }

    @Test func aBlockerReplacesUpdateNow() async throws {
        let (server, store) = try started { $0.state.setUpdateScenario(.blocked) }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.updatePresentation.kind == .blocked })
        #expect(!store.updatePresentation.showsUpdateNow)
        #expect(store.updatePresentation.detail?.isEmpty == false)
    }

    @Test func losingTheConnectionWhileInstallingReadsAsRestartingThenFallsBack() async throws {
        let (server, store) = try started(grace: .milliseconds(700)); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded && store.connection == .connected })
        server.state.setUpdateStatus(UpdateStatus(currentVersion: "0.1.0", phase: .installing, available: server.state.updateStatus.available))
        #expect(await waitUntil { store.updatePresentation.kind == .installing })
        server.stop()
        #expect(await waitUntil { store.updatePresentation.kind == .restarting })
        #expect(await waitUntil(timeout: .seconds(5)) { store.updatePresentation.kind != .restarting })
    }

    @Test func aDropWithoutAnInstallIsNotARestart() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded && store.connection == .connected })
        server.stop()
        #expect(await waitUntil { if case .disconnected = store.connection { return true }; return false })
        #expect(store.updatePresentation.kind != .restarting)
    }

    @Test func updateAvailableNoticesReachTheNotifier() async throws {
        let notifier = RecordingNotifier()
        let (server, store) = try started(notifier: notifier); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        server.state.announceUpdate()
        #expect(await waitUntil { notifier.posted.contains { $0.0 == .updateAvailable } })
    }

    @Test func checkNowAsksCoreAndStoresTheAnswer() async throws {
        let (server, store) = try started { $0.state.setUpdateScenario(.none) }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.updateStatus != nil })
        let before = store.updateStatus?.lastChecked
        await store.checkForUpdates()
        #expect(server.receivedMethods.contains("updates.check"))
        #expect(store.updateStatus?.lastChecked != nil && store.updateStatus?.lastChecked != before)
    }

    @Test func theCheckSettingSurvivesSavingFromTheApp() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var s = store.settings
        s.checkForUpdates = false
        #expect(await store.saveSettings(s))
        #expect(server.state.settings.checkForUpdates == false)
        s.pollIntervalSeconds = 300
        #expect(await store.saveSettings(s))
        #expect(!store.settings.checkForUpdates)
    }
}
