import Testing
@testable import SwitchyardKit

/// Where an agent from an Inbox item works (docs/superpowers/specs/2026-12-28-terminals-and-places-design.md, section 1).
@Suite struct WorkPlaceTests {
    @Test func onlyTheChosenPlaceIsNeededAndSent() {
        var place = WorkPlace()
        #expect(place.kind == .worktree)
        #expect(!place.isReady(repo: "", branch: "b"))
        #expect(!place.isReady(repo: "/r", branch: ""))
        #expect(place.isReady(repo: "/r", branch: "b"))

        place.kind = .folder
        #expect(!place.isReady(repo: "/r", branch: "b"))
        place.folder = "/notes"
        #expect(place.isReady(repo: "", branch: ""))
        #expect(place.request(repo: "/r", branch: "b", baseBranch: "main") == .folder(path: "/notes"))

        place.kind = .scratch
        #expect(place.isReady(repo: "", branch: ""))
        #expect(place.request(repo: "/r", branch: "b", baseBranch: "main") == .scratch)

        // What was typed for another place is still there.
        place.kind = .folder
        #expect(place.folder == "/notes")
    }

    @Test func aTemplateBringsItsPlaceAndItsFolder() {
        var place = WorkPlace()
        place.take(AgentTemplate(id: "t", name: "n", workspace: .folder, repoPath: "/own", firstPrompt: ""))
        #expect(place == WorkPlace(kind: .folder, folder: "/own"))
        place.take(AgentTemplate(id: "u", name: "n", workspace: .scratch, firstPrompt: ""))
        #expect(place.kind == .scratch)
        place.take(nil)
        #expect(place.kind == .worktree)
    }
}
