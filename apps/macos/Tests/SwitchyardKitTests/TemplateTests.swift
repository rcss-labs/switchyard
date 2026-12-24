import Foundation
import Synchronization
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Templates".
@Suite struct BlankTests {
    @Test func blanksAreWordsInBracesAndAreFilledInOnePass() {
        let text = #"Fix {ticket}: {what to test} {ticket} {a_b-c} {} { } {x.y} {"json": 1}"#
        #expect(Blanks.names(in: text) == ["ticket", "what to test", "a_b-c"])
        #expect(Blanks.fill("A {x} B {y} {z}", ["x": "{y}", "y": "2"]) == "A {y} B 2 {z}")
        #expect(Blanks.parts("A {x} B {y}", ["x": "1"]) == [.text("A "), .filled("1"), .text(" B "), .blank("y")])
    }

    private func ticket(_ title: String, url: String = "https://acme.atlassian.net/browse/DO-4755", source: SourceKind = .jira, body: String = "") -> SourceItem {
        SourceItem(id: "i", source: source, externalId: source == .github ? "acme/infra#231" : "DO-4755", url: url, title: title, body: body, status: "")
    }

    private let fix = AgentTemplate(name: "Fix", branchPattern: "fix/{ticket}-{title}", firstPrompt: "Fix {ticket}: {title}\n{description}\n{bug} {link}")

    @Test func aTicketFillsItsOwnBlanksAndTheRestAreAsked() {
        var fill = TemplateFill(fix, item: ticket("Keep {bug} and {braces}", body: "It says {bug}."))
        #expect(fill.blanks == ["bug"])
        #expect(!fill.isComplete)
        fill.values["bug"] = "the port alarm"
        #expect(fill.isComplete)
        #expect(fill.message == "Fix DO-4755: Keep {bug} and {braces}\nIt says {bug}.\nthe port alarm https://acme.atlassian.net/browse/DO-4755")
        #expect(fill.branch == "fix/DO-4755-keep-bug-and-braces")
    }

    @Test func withNoTicketEveryBlankIsAsked() {
        let fill = TemplateFill(fix, item: nil)
        #expect(fill.blanks == ["ticket", "title", "description", "bug", "link"])
        #expect(!fill.isComplete)
    }

    @Test func aPullRequestIsItsAddressAndHebrewStaysInABranch() {
        let review = AgentTemplate(name: "Review", branchPattern: "review/{title}", firstPrompt: "Review {pull request}.")
        let fill = TemplateFill(review, item: ticket("תיקון ההתראה / now!", url: "https://github.com/acme/infra/pull/231", source: .github))
        #expect(fill.blanks.isEmpty)
        #expect(fill.message == "Review https://github.com/acme/infra/pull/231.")
        #expect(fill.branch == "review/תיקון-ההתראה-now")
        // A Jira ticket is not a pull request: the owner says which one is meant.
        #expect(TemplateFill(review, item: ticket("x")).blanks == ["pull request"])
    }

    @Test func aTemplateWithNoPatternHasNoBranch() {
        #expect(TemplateFill(AgentTemplate(name: "a", firstPrompt: "go"), item: nil).branch == nil)
        #expect(TemplateFill(AgentTemplate(name: "a", branchPattern: "{x}", firstPrompt: ""), item: nil).branch == nil)
    }
}

extension BlankTests {
    @Test func aBlanksNameHasABoundSoALongTextIsReadAtOnce() {
        let long = String(repeating: "a", count: 64)
        #expect(Blanks.names(in: "{\(long)} {\(long)a}") == [long])
        let began = ContinuousClock.now
        #expect(Blanks.names(in: "{" + String(repeating: "a", count: 32 * 1024)).isEmpty)
        #expect(ContinuousClock.now - began < .seconds(1))
    }

    @Test func aBranchFromATitleIsAlwaysAGitName() {
        let item = SourceItem(id: "i", source: .jira, externalId: "DO-1", url: "", title: "Fix a..b in x.lock.", body: "", status: "")
        func branch(_ pattern: String) -> String? { TemplateFill(AgentTemplate(name: "a", branchPattern: pattern, firstPrompt: ""), item: item).branch }
        #expect(branch("{title}") == "fix-a.b-in-x")
        #expect(branch(".hidden/{title}/y.lock") == "hidden/fix-a.b-in-x/y")
        #expect(branch("a.lock.lock/..b..") == "a/b")
        // The cut at 100 must not leave one behind either.
        let cut = branch(String(repeating: "a", count: 95) + ".lockmore")
        #expect(cut == String(repeating: "a", count: 95))
    }

    @Test func anotherCardKeepsWhatWasTypedForTheSameBlank() {
        var first = TemplateFill(AgentTemplate(id: "a", name: "a", firstPrompt: "{bug} {area}"), item: nil)
        first.values = ["bug": "the alarm", "area": "infra"]
        let next = TemplateFill(AgentTemplate(id: "b", name: "b", firstPrompt: "{bug} {why}"), item: nil, keeping: first)
        #expect(next.message == "the alarm {why}")
    }

    @Test func theBranchFieldFollowsTheBlanksUntilItIsEdited() {
        var field = BranchField()
        #expect(field.shown("fix/{x}") == "fix/{x}")
        field.set("fix/a", auto: "fix/a")
        #expect(field.shown("fix/ab") == "fix/ab")
        field.set("mine", auto: "fix/ab")
        #expect(field.shown("fix/abc") == "mine")
    }
}

@MainActor @Suite(.serialized) struct TemplateStoreTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private var seeded: [String] { ["Review a pull request", "Find a bug", "Upgrade dependencies", "Explain this repository", "Write tests"] }

    @Test func templatesAreReadAndFollowTheirEvent() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        #expect(templates.supported == true)
        #expect(templates.list.map(\.name) == seeded)
        // Saved by another window.
        _ = try await store.client.saveTemplate(AgentTemplate(name: "Mine", firstPrompt: "go"))
        #expect(await waitUntil { templates.list.count == 6 })
    }

    @Test func unsavedEditsStayUntilTheyAreSaved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        var first = try #require(templates.list.first)
        first.name = ""
        templates.edit(first)
        await templates.reload()
        #expect(templates.shown(first.id)?.name == "")
        #expect(templates.isUnsaved(first.id))
        #expect(await templates.save(first.id) == nil)
        #expect(templates.problem != nil)
        #expect(templates.isUnsaved(first.id))
        first.name = "Review it"
        templates.edit(first)
        #expect(await templates.save(first.id) == first.id)
        #expect(!templates.isUnsaved(first.id))
        #expect(templates.list.first?.name == "Review it")
        #expect(templates.problem == nil)
    }

    @Test func aNewTemplateIsInTheListBeforeItIsSaved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let key = templates.add()
        #expect(templates.selection == key)
        #expect(templates.rows.count == 6)
        #expect(templates.list.count == 5)
        var draft = try #require(templates.shown(key))
        draft.name = "Deploy"
        templates.edit(draft, as: key)
        let id = try #require(await templates.save(key))
        #expect(!id.isEmpty)
        #expect(templates.rows.map(\.template.name) == seeded + ["Deploy"])
        #expect(templates.selection == id)
        // Another one that is thrown away is gone.
        let other = templates.add()
        templates.revert(other)
        #expect(templates.rows.count == 6)
    }

    @Test func aDeletedTemplateComesBackWhereItWas() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let second = templates.list[1]
        await templates.delete(second.id)
        #expect(templates.list.count == 4)
        #expect(templates.deleted?.name == "Find a bug")
        await templates.undoDelete()
        #expect(templates.list.map(\.name) == seeded)
        #expect(templates.list[1] == second)
        #expect(templates.deleted == nil)
    }

    @Test func templatesAreDuplicatedAndSorted() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        await templates.duplicate(templates.list[0].id)
        #expect(templates.list.last?.name == "Review a pull request copy")
        #expect(templates.selection == templates.list.last?.id)
        await templates.move(from: IndexSet(integer: 5), to: 0)
        #expect(templates.list.first?.name == "Review a pull request copy")
        #expect(server.receivedMethods.contains("templates.sort"))
    }

    @Test func exportedTemplatesAreImportedWithoutOverwritingAny() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let file = try templates.exported()
        var changed = templates.list[0]
        changed.name = "Changed here"
        templates.edit(changed)
        _ = await templates.save(changed.id)
        await templates.delete(templates.list[1].id)
        let report = await templates.importFile(file)
        // The changed one comes in beside it, the deleted one comes back, three are there already.
        #expect(report == "2 templates added, 3 already there.")
        #expect(templates.list.map(\.name).sorted() == (seeded + ["Changed here"]).sorted())
        #expect(await templates.importFile(Data("nonsense".utf8)) == "This file has no templates.")
    }

    /// Holds back the answer of one reload, with the list as it is now, so that it comes after a change made here.
    private func lateReload(_ server: FakeCoreServer, _ templates: TemplatesModel) async -> Task<Void, Never> {
        let before = templates.list
        let answered = Mutex(false)
        server.delays["templates.list"] = .milliseconds(300)
        server.override = { method, _ in
            guard method == "templates.list", answered.withLock({ done in defer { done = true }; return !done }) else { return nil }
            return .success(try! JSONValue(encoding: before))
        }
        let asked = server.receivedMethods.filter { $0 == "templates.list" }.count
        let reload = Task { await templates.reload() }
        _ = await waitUntil { server.receivedMethods.filter { $0 == "templates.list" }.count > asked }
        // The change's own event is not here yet.
        server.state.emit = nil
        return reload
    }

    @Test func aReloadAskedBeforeADeleteDoesNotBringTheTemplateBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let reload = await lateReload(server, templates)
        await templates.delete(templates.list[1].id)
        await reload.value
        #expect(templates.list.map(\.name) == seeded.filter { $0 != "Find a bug" })
    }

    @Test func aReloadAskedBeforeANewTemplateWasSavedMakesNoCopyOfIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let reload = await lateReload(server, templates)
        let id = try #require(await templates.save(templates.add(AgentTemplate(name: "Deploy", firstPrompt: "go"))))
        var draft = try #require(templates.shown(id))
        draft.firstPrompt = "go on"
        templates.edit(draft)
        await reload.value
        #expect(templates.rows.map(\.template.name) == seeded + ["Deploy"])
        #expect(templates.selection == id)
        #expect(templates.problem == nil)
    }

    @Test func aRunningAgentGivesATemplateThatIsNotSavedYet() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let template = try #require(await store.templates.fromSession("s1"))
        #expect(template.id.isEmpty)
        #expect(!template.name.isEmpty)
        #expect(store.templates.list.count == 5)
    }

    @Test func anOlderCoreHasNoTemplates() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.templatesSupported = false
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.templates.supported == false })
        #expect(store.templates.list.isEmpty)
        #expect(!store.jumpResults("template").contains { $0.title == "Templates" })
    }

    @Test func jumpFindsATemplateAndStartsFromIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let entry = try #require(store.jumpResults("find a bug").first { $0.title == "New agent: Find a bug" })
        store.jump(entry.action)
        #expect(store.showNewAgent)
        #expect(store.newAgentTemplate == "find-bug")
        #expect(store.jumpResults("templ").contains { $0.title == "Templates" })
    }

    @Test func savingTwiceMakesOneTemplate() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let key = templates.add(AgentTemplate(name: "Deploy", firstPrompt: "go"))
        server.delays = ["templates.save": .milliseconds(200)]
        async let first = templates.save(key)
        #expect(await waitUntil { templates.saving.contains(key) })
        _ = await templates.save(key)
        _ = await first
        #expect(server.receivedMethods.filter { $0 == "templates.save" }.count == 1)
        #expect(templates.list.count == 6)
        #expect(templates.saving.isEmpty)
    }

    @Test func onlyTheFieldsEditedHereAreKeptWhenAnotherAppSaves() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        let first = try #require(templates.list.first)
        var mine = first
        mine.name = "My name"
        templates.edit(mine)
        var theirs = first
        theirs.firstPrompt = "Their prompt"
        _ = try await store.client.saveTemplate(theirs)
        #expect(await waitUntil { templates.shown(first.id)?.firstPrompt == "Their prompt" })
        #expect(templates.shown(first.id)?.name == "My name")
        _ = await templates.save(first.id)
        #expect(templates.list.first?.name == "My name")
        #expect(templates.list.first?.firstPrompt == "Their prompt")
    }

    @Test func editsOfATemplateDeletedElsewhereStayAndSaySo() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        var mine = try #require(templates.list.first)
        mine.name = "My name"
        templates.selection = mine.id
        templates.edit(mine)
        try await store.client.deleteTemplate(mine.id)
        #expect(await waitUntil { templates.list.count == 4 && templates.problem != nil })
        #expect(templates.problem == "“Review a pull request” was deleted elsewhere. Your edits are kept as a new template.")
        let row = try #require(templates.rows.last)
        #expect(row.unsaved && row.template.name == "My name" && row.template.id.isEmpty)
        #expect(templates.selection == row.id)
    }

    @Test func undoCoversEveryDeleteWithItsUnsavedEdits() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let templates = store.templates
        var edited = templates.list[1]
        edited.name = "Edited, not saved"
        templates.edit(edited)
        await templates.delete(edited.id)
        await templates.delete(templates.list[2].id)
        let new = templates.add(AgentTemplate(name: "Draft", firstPrompt: "go"))
        await templates.delete(new)
        #expect(templates.deleted?.name == "Draft")
        await templates.undoDelete()
        #expect(templates.shown(new)?.name == "Draft")
        await templates.undoDelete()
        await templates.undoDelete()
        #expect(templates.deleted == nil)
        #expect(templates.list.map(\.name) == seeded)
        #expect(templates.shown(edited.id)?.name == "Edited, not saved")
        #expect(templates.isUnsaved(edited.id))
    }

    @Test func importSaysWhatItCouldNotReadAndKeepsNoUnknownWorkspace() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let file = #"[{"name":"Fine","first_prompt":"go"},{"name":"Cloud","workspace":"container","first_prompt":"go"},{"first_prompt":"no name"},7]"#
        #expect(await store.templates.importFile(Data(file.utf8)) == "1 template added, 3 could not be read.")
        #expect(store.templates.list.map(\.name) == seeded + ["Fine"])
        #expect(await store.templates.importFile(Data(#"[{"workspace":"x"}]"#.utf8)) == "1 entry could not be read.")
    }

    @Test func unsavedTemplateEditsAndTypedCommentsCountAsUnsaved() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.unsavedWork.isEmpty)
        // A new one that nothing was written into is not worth a question.
        store.templates.add()
        #expect(store.unsavedWork.isEmpty)
        var first = try #require(store.templates.list.first)
        first.name = "Mine"
        store.templates.edit(first)
        store.itemActions.setText("  \n", for: "i7")
        #expect(store.unsavedWork == ["The template “Mine” is not saved."])
        store.itemActions.setText("On Monday", for: "i6")
        #expect(store.unsavedWork == ["The template “Mine” is not saved.", "A comment you typed is not sent."])
    }
}
