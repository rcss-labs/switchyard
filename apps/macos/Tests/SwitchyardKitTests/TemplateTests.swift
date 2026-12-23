import Foundation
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
}
