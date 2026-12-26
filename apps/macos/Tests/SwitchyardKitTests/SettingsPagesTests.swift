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
        #expect(SettingsPage.allCases.map(\.rawValue) == ["General", "Sources", "Agents", "Repositories", "Credentials", "Hosts",
                                                          "Finishing work", "Templates", "Obsidian export", "Disk"])
        #expect(SettingsPage.shown(templates: nil, disk: true) == SettingsPage.allCases)
        #expect(SettingsPage.shown(templates: false, disk: false) == SettingsPage.allCases.filter { $0 != .templates && $0 != .disk })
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
        #expect(drafts.bar(.general, stored: CoreSettings(), saving: false, error: nil) == nil)
        drafts.awsAmount = "nonsense"
        #expect(drafts.bar(.sources, stored: CoreSettings(), saving: false, error: nil)?.bad == true)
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
        let drafts = SettingsDrafts()
        #expect(SettingsPage.allCases.allSatisfy { !store.hasUnsaved($0, drafts) })
        _ = store.templates.add(AgentTemplate(name: "Deploy", firstPrompt: "go"))
        #expect(SettingsPage.allCases.filter { store.hasUnsaved($0, drafts) } == [.templates])
        drafts.awsAmount = "nonsense"
        #expect(SettingsPage.allCases.filter { store.hasUnsaved($0, drafts) } == [.sources, .templates])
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
}
