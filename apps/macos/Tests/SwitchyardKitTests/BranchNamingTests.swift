import Testing
@testable import SwitchyardKit

@Suite struct BranchNamingTests {
    @Test func jiraKeyKeepsCaseAndSlugsTheTitle() {
        #expect(BranchNaming.suggest(externalId: "DO-4631", title: "Move dev Mongo to DocumentDB") == "DO-4631-move-dev-mongo-to-documentdb")
    }
    @Test func pullRequestIdsAreMadeSafeForGit() {
        #expect(BranchNaming.suggest(externalId: "acme/infra#231", title: "Bump EKS module!") == "acme-infra-231-bump-eks-module")
    }
    @Test func longTitlesAreTruncatedOnAWordBoundary() {
        let name = BranchNaming.suggest(externalId: "DO-1", title: "one two three four five six seven eight nine ten eleven twelve")
        #expect(name.count <= 50)
        #expect(!name.hasSuffix("-"))
    }
    @Test func emptyTitleFallsBackToTheKey() {
        #expect(BranchNaming.suggest(externalId: "DO-9", title: "  ") == "DO-9")
    }
    /// A Slack message has only ids that nobody reads: they name no branch, agent or preview.
    @Test func aSlackMessageIsNamedByItsTitleAlone() {
        let slack = SourceItem(id: "slack:C1:1766400000.000100", source: .slack, externalId: "C1:1766400000.000100", url: "", title: "Raise the upload limit", body: "", status: "reacted")
        #expect(BranchNaming.suggest(for: slack) == "raise-the-upload-limit")
        #expect(slack.numberedTitle(separator: " ") == "Raise the upload limit")
        let ticket = SourceItem(id: "jira:DO-1", source: .jira, externalId: "DO-1", url: "", title: "Fix it", body: "", status: "To Do")
        #expect(BranchNaming.suggest(for: ticket) == "DO-1-fix-it")
        #expect(ticket.numberedTitle(separator: ": ") == "DO-1: Fix it")
    }

    @Test func scratchBranchUsesDateAndCounter() {
        #expect(BranchNaming.scratch(date: "2026-12-21", n: 3) == "scratch/2026-12-21-3")
    }
}
