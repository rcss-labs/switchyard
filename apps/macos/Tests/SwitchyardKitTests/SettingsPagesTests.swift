import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The side menu of the settings, which page has unsaved edits, and when the bar with "Save" shows.
@MainActor @Suite(.serialized) struct SettingsPagesTests {
    private func changed(_ edit: (inout CoreSettings) -> Void, of settings: CoreSettings = CoreSettings()) -> CoreSettings {
        var copy = settings
        edit(&copy)
        return copy
    }

    @Test func thePagesAndTheirOrder() {
        #expect(SettingsPage.allCases.map(\.rawValue) == ["General", "Sources", "Agents", "Repositories", "Connections", "Credentials", "Hosts",
                                                          "Finishing work", "Templates", "Obsidian export", "Telemetry", "Disk"])
        #expect(SettingsPage.shown(templates: nil, disk: true, telemetry: true, connections: true) == SettingsPage.allCases)
        #expect(SettingsPage.shown(templates: false, disk: false) == SettingsPage.allCases.filter { $0 != .templates && $0 != .disk && $0 != .telemetry && $0 != .connections })
    }

    @Test func aStoredNameOpensItsPageAlsoTheOldOne() {
        func opened(_ name: String, templates: Bool? = true, disk: Bool = true) -> SettingsPage { .chosen(name, templates: templates, disk: disk) }
        #expect(opened("Finish defaults") == .finish)
        #expect(opened("Finishing work") == .finish)
        #expect(opened("Repositories") == .repositories)
        #expect(opened("no such page") == .general)
        #expect(opened("Disk", disk: false) == .general)
        #expect(opened("Templates", templates: false) == .general)
    }

    @Test func upAndDownMoveTheChoiceAndStopAtTheEnds() {
        let pages = SettingsPage.shown(templates: false, disk: false)
        #expect(SettingsPage.general.moved(by: 1, in: pages) == .sources)
        #expect(SettingsPage.general.moved(by: -1, in: pages) == .general)
        #expect(SettingsPage.finish.moved(by: 1, in: pages) == .obsidian)
        #expect(SettingsPage.obsidian.moved(by: 1, in: pages) == .obsidian)
    }

    @Test func onlyThePageWithUnsavedEditsHasADot() {
        let drafts = SettingsDrafts()
        let stored = CoreSettings()
        #expect(SettingsPage.allCases.allSatisfy { !drafts.isUnsaved($0, stored: stored) })
        drafts.edit(.general, changed { $0.scratchRoot = "~/other" }, stored: stored)
        #expect(SettingsPage.allCases.filter { drafts.isUnsaved($0, stored: stored) } == [.general])
        #expect(drafts.draft(.general, stored: stored).scratchRoot == "~/other")
        // Typed back.
        drafts.edit(.general, stored, stored: stored)
        #expect(!drafts.isUnsaved(.general, stored: stored))
        // What was saved elsewhere since is no edit of this page, also while the page is not shown.
        let later = changed { $0.obsidianExportDir = "~/notes" }
        #expect(!drafts.isUnsaved(.general, stored: later))
        drafts.edit(.general, changed { $0.scratchRoot = "~/other" }, stored: stored)
        drafts.revert(.general)
        #expect(!drafts.isUnsaved(.general, stored: stored))
    }

    @Test func anAmountThatCannotBeSavedMarksSources() {
        let drafts = SettingsDrafts()
        drafts.awsAmount = "nonsense"
        #expect(SettingsPage.allCases.filter { drafts.isUnsaved($0, stored: CoreSettings()) } == [.sources])
        drafts.revert(.sources)
        #expect(!drafts.isUnsaved(.sources, stored: CoreSettings()))
    }

    @Test func theBarShowsOnlyWhenSomethingDiffersIsBeingSavedIsBlockedOrFailed() throws {
        #expect(SaveBarState(unsaved: false, saving: false, blocked: nil, error: nil) == nil)
        #expect(SaveBarState(unsaved: true, saving: false, blocked: nil, error: nil) == SaveBarState(text: "You have unsaved changes", bad: false))
        #expect(SaveBarState(unsaved: false, saving: true, blocked: nil, error: nil)?.text == "Saving…")
        #expect(SaveBarState(unsaved: true, saving: false, blocked: "No amount", error: "older") == SaveBarState(text: "No amount", bad: true))
        #expect(SaveBarState(unsaved: false, saving: false, blocked: nil, error: "Core said no") == SaveBarState(text: "Core said no", bad: true))
        let drafts = SettingsDrafts()
        #expect(drafts.bar(.general, stored: CoreSettings()) == nil)
        drafts.awsAmount = "nonsense"
        #expect(drafts.bar(.sources, stored: CoreSettings())?.bad == true)
    }

    @Test func aRepositoryIsAddedAndEditedOnItsPage() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let before = store.repos.count
        var repo = RepoConfig.added(path: "/tmp/invented/shop", agent: .codex)
        #expect(repo.defaultBaseBranch == "main" && repo.defaultAgent == .codex && repo.worktreeRoot == "/tmp/invented/shop-worktrees")
        #expect(await store.saveRepo(repo))
        #expect(store.repos.count == before + 1)
        repo.defaultBaseBranch = "develop"
        #expect(await store.saveRepo(repo))
        #expect(store.repos.count == before + 1)
        #expect(store.repos.first { $0.path == repo.path }?.defaultBaseBranch == "develop")
    }

    @Test func aTemplateThatIsNotSavedMarksTemplates() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.templates.supported == true })
        #expect(SettingsPage.allCases.allSatisfy { !store.hasUnsaved($0) })
        _ = store.templates.add(AgentTemplate(name: "Deploy", firstPrompt: "go"))
        #expect(SettingsPage.allCases.filter { store.hasUnsaved($0) } == [.templates])
        store.settingsDrafts.awsAmount = "nonsense"
        #expect(SettingsPage.allCases.filter { store.hasUnsaved($0) } == [.sources, .templates])
    }

    private func loaded(_ prepare: (FakeCoreServer) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        prepare(server)
        try server.start()
        let store = makeStore(server: server); store.start()
        #expect(await waitUntil { store.hasLoaded && store.templates.supported == true })
        return (server, store)
    }

    private func type(_ store: AppStore, _ page: SettingsPage, _ change: (inout CoreSettings) -> Void) {
        var draft = store.settingsDrafts.draft(page, stored: store.settings)
        change(&draft)
        store.settingsDrafts.edit(page, draft, stored: store.settings)
    }

    @Test func whatIsNotSavedIsStillThereAfterAnotherScreen() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.route = .settings
        type(store, .general) { $0.scratchRoot = "~/not-saved" }
        store.route = .inbox
        store.route = .settings
        #expect(store.settingsDrafts.draft(.general, stored: store.settings).scratchRoot == "~/not-saved")
        #expect(store.hasUnsaved(.general))
    }

    @Test func aSaveDropsWhatItSent() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        type(store, .general) { $0.scratchRoot = "~/sent" }
        await store.save(.general)
        #expect(store.settings.scratchRoot == "~/sent")
        #expect(!store.hasUnsaved(.general))
        #expect(store.settingsDrafts.bar(.general, stored: store.settings) == nil)
    }

    @Test func whatIsTypedWhileASaveIsOnItsWayStays() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let before = store.settings.scratchRoot
        server.delays = ["settings.save": .milliseconds(300)]
        type(store, .general) { $0.scratchRoot = "~/sent" }
        async let save: Void = store.save(.general)
        #expect(await waitUntil { store.settingsDrafts.isSaving(.general) })
        #expect(store.settingsDrafts.bar(.general, stored: store.settings)?.text == "Saving…")
        // One field typed back to what it was, another one new.
        type(store, .general) { $0.scratchRoot = before; $0.graduateRoot = "~/later" }
        // As when Core's event arrives before its answer.
        store.settingsDrafts.follow(.general, stored: store.settings)
        await save
        let draft = store.settingsDrafts.draft(.general, stored: store.settings)
        #expect(store.settings.scratchRoot == "~/sent")
        #expect(draft.scratchRoot == before && draft.graduateRoot == "~/later")
        #expect(store.hasUnsaved(.general) && !store.settingsDrafts.isSaving(.general))
    }

    @Test func anAmountTypedWhileSourcesIsSavedStays() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["settings.save": .milliseconds(300)]
        type(store, .sources) { $0.pollIntervalSeconds += 30 }
        async let save: Void = store.save(.sources)
        #expect(await waitUntil { store.settingsDrafts.isSaving(.sources) })
        store.settingsDrafts.awsAmount = "nonsense"
        await save
        #expect(store.settingsDrafts.awsAmount == "nonsense")
    }

    @Test func aRefusalBelongsToItsPageAndGoesWhenTheEditIsUndone() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let drafts = store.settingsDrafts
        let before = store.settings.codexPath
        type(store, .agents) { $0.codexPath = "/no/such/codex" }
        type(store, .general) { $0.scratchRoot = "~/other" }
        await store.save(.agents)
        #expect(drafts.bar(.agents, stored: store.settings)?.text.contains("/no/such/codex") == true)
        #expect(drafts.bar(.general, stored: store.settings) == SaveBarState(text: "You have unsaved changes", bad: false))
        type(store, .agents) { $0.codexPath = before }
        #expect(drafts.bar(.agents, stored: store.settings) == nil)
        type(store, .agents) { $0.codexPath = "/no/such/codex" }
        #expect(drafts.bar(.agents, stored: store.settings)?.bad == false, "the old refusal does not come back")
        await store.save(.agents)
        drafts.revert(.agents)
        #expect(drafts.bar(.agents, stored: store.settings) == nil)
    }

    @Test func aRefusedSaveDoesNotSendBackWhatChangedMeanwhile() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["settings.save": .milliseconds(300)]
        type(store, .agents) { $0.codexPath = "/no/such/codex" }
        async let save: Void = store.save(.agents)
        #expect(await waitUntil { server.receivedMethods.contains("settings.save") })
        // Only that one is slow: the change below is here before the refusal.
        server.delays = [:]
        // Another app, or a connect: a key this page did not touch.
        var elsewhere = store.settings
        elsewhere.scratchRoot = "~/from-elsewhere"
        #expect(await store.saveSettings(elsewhere))
        #expect(store.settingsDrafts.isSaving(.agents))
        store.settingsDrafts.follow(.agents, stored: store.settings)
        await save
        #expect(store.settingsDrafts.bar(.agents, stored: store.settings)?.bad == true)
        #expect(store.settingsDrafts.draft(.agents, stored: store.settings).scratchRoot == "~/from-elsewhere")
        type(store, .agents) { $0.codexPath = ""; $0.pollIntervalSeconds += 30 }
        await store.save(.agents)
        #expect(store.settings.scratchRoot == "~/from-elsewhere")
    }

    @Test func theBarOfATemplateWithoutANameSaysWhySaveIsOff() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let key = store.templates.add(AgentTemplate(name: "  ", firstPrompt: "go"))
        #expect(store.templates.bar(key) == SaveBarState(text: "Give the template a name to save it.", bad: true))
        #expect(!store.templates.canSave(key))
        store.templates.edit(AgentTemplate(name: "Deploy", firstPrompt: "go"), as: key)
        #expect(store.templates.bar(key)?.bad == false && store.templates.canSave(key))
    }

    @Test func settingsAreOpenedAtTheAskedPage() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let defaults = try #require(UserDefaults(suiteName: "sy-settings-tests"))
        defer { defaults.removePersistentDomain(forName: "sy-settings-tests") }
        store.openSettings(.sources, in: defaults)
        #expect(store.route == .settings)
        #expect(defaults.string(forKey: "settings.pane") == "Sources")
    }

    @Test func thePaletteFindsRepositoriesAndFinishingWork() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        func pages(_ typed: String) -> [JumpAction] { store.jumpResults(typed).filter { $0.group == .settings }.map(\.action) }
        #expect(pages("repositories") == [.settings(pane: "Repositories")])
        #expect(pages("finishing") == [.settings(pane: "Finishing work")])
        #expect(pages("finish defaults").isEmpty)
    }

    @Test func thePaletteFindsTelemetryOnlyWhenTheSettingsHaveIt() async throws {
        func telemetryPages(offered: Bool) async throws -> [JumpAction] {
            let server = FakeCoreServer(socketPath: tempSocketPath())
            if offered { server.offerTelemetry() }
            try server.start(); defer { server.stop() }
            let store = makeStore(server: server); store.start(); defer { store.stop() }
            #expect(await waitUntil { store.hasLoaded })
            return store.jumpResults("telemetry").filter { $0.group == .settings }.map(\.action)
        }
        #expect(try await telemetryPages(offered: true) == [.settings(pane: "Telemetry")])
        #expect(try await telemetryPages(offered: false).isEmpty)
    }

    /// A read that fails must not put back the settings of an earlier read: nothing is sent.
    @Test func aSaveSendsNothingWhenTheSettingsCannotBeRead() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.override = { method, _ in
            method == "settings.get" ? .failure(RPCFailure(CoreError.refusedCode, "The settings cannot be read.")) : nil
        }
        var new = store.settings
        new.scratchRoot = "~/changed"
        let before = server.receivedMethods.count
        #expect(await store.saveSettings(new) == false)
        #expect(!server.receivedMethods.dropFirst(before).contains("settings.save"))
        #expect(store.settingsError != nil)
    }
}
