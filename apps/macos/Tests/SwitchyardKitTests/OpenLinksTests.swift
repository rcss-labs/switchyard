import Foundation
import Testing
@testable import SwitchyardKit

struct ExternalLinkTests {
    @Test func onlyHttpsIsOpened() {
        #expect(ExternalLinks.safeURL("https://github.com/acme/infra/pull/1")?.absoluteString == "https://github.com/acme/infra/pull/1")
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "x-apple.systempreferences:foo", "ssh://host/x", "slack://open?team=T1",
                    "http://example.com/x", "//example.com/x", "example.com", "", "   ", "https://", "https:///x"] {
            #expect(ExternalLinks.safeURL(bad) == nil, "\(bad)")
        }
    }

    @Test func httpIsOnlyForTheConfiguredJiraBase() {
        let base = "http://jira.internal:8080"
        #expect(ExternalLinks.safeURL("http://jira.internal:8080/browse/DO-1", source: .jira, jiraBaseUrl: base) != nil)
        #expect(ExternalLinks.safeURL("http://jira.internal:8080/browse/DO-1", source: .github, jiraBaseUrl: base) == nil)
        #expect(ExternalLinks.safeURL("http://evil.example/browse/DO-1", source: .jira, jiraBaseUrl: base) == nil)
        #expect(ExternalLinks.safeURL("http://jira.internal:8080.evil.example/x", source: .jira, jiraBaseUrl: base) == nil)
        #expect(ExternalLinks.safeURL("http://jira.internal:8080/browse/DO-1", source: .jira, jiraBaseUrl: "https://acme.atlassian.net") == nil)
    }

    @Test func labelsNameTheSource() {
        #expect(ExternalLinks.openLabel(for: .jira) == "Open in Jira")
        #expect(ExternalLinks.openLabel(for: .github) == "Open in GitHub")
        #expect(ExternalLinks.openLabel(for: .slack) == "Open in Slack")
    }

    private func item(_ source: SourceKind, _ url: String) -> SourceItem {
        SourceItem(id: "i1", source: source, externalId: "X-1", url: url, title: "t", body: "b", status: "s", seen: true, dismissed: false, updatedAt: Date())
    }

    @Test func anItemLinkIsNamedAndSkippedWhenTheAddressIsNotAllowed() {
        let ok = ExternalLinks.link(for: item(.slack, "https://acme.slack.com/archives/C/p1"), jiraBaseUrl: "")
        #expect(ok?.label == "Open in Slack" && ok?.url.host == "acme.slack.com")
        #expect(ExternalLinks.link(for: item(.jira, "javascript:alert(1)"), jiraBaseUrl: "") == nil)
    }

    @Test func anAgentLinksToItsItemAndItsPullRequest() {
        var s = Session(id: "s1", name: "n", sourceItemId: "i1", prUrl: "https://github.com/acme/infra/pull/9")
        let items = [item(.jira, "https://acme.atlassian.net/browse/DO-1")]
        let links = ExternalLinks.links(for: s, items: items, jiraBaseUrl: "")
        #expect(links.map(\.label) == ["Open in Jira", "Open pull request"])
        s.sourceItemId = "gone"; s.prUrl = "file:///tmp/x"
        #expect(ExternalLinks.links(for: s, items: items, jiraBaseUrl: "").isEmpty)
        s.sourceItemId = nil; s.prUrl = nil
        #expect(ExternalLinks.links(for: s, items: items, jiraBaseUrl: "").isEmpty)
    }
}

struct WorkspaceActionTests {
    private func session(host: String = localHostName, path: String = "/Users/me/work/s1") -> Session { Session(id: "s1", name: "n", host: host, path: path) }

    @Test func opensInVSCodeWhenInstalled() {
        let a = WorkspaceAction.decide(session: session(), vscodeInstalled: true, folderExists: true)
        #expect(a.target == .vscode && a.label == "Open in VS Code" && a.isEnabled && a.disabledReason == nil)
    }

    @Test func showsInFinderOtherwise() {
        let a = WorkspaceAction.decide(session: session(), vscodeInstalled: false, folderExists: true)
        #expect(a.target == .finder && a.label == "Show in Finder" && a.isEnabled)
    }

    @Test func aRemoteAgentHasNoFolderOnThisMac() {
        let a = WorkspaceAction.decide(session: session(host: "buildbox"), vscodeInstalled: true, folderExists: true)
        #expect(!a.isEnabled && a.disabledReason?.contains("buildbox") == true)
    }

    @Test func aMissingFolderIsExplained() {
        let a = WorkspaceAction.decide(session: session(), vscodeInstalled: true, folderExists: false)
        #expect(!a.isEnabled && a.disabledReason != nil && a.label == "Open in VS Code")
        #expect(!WorkspaceAction.decide(session: session(path: ""), vscodeInstalled: false, folderExists: true).isEnabled)
    }

    @Test func tildeIsExpandedForTheFolder() {
        #expect(WorkspaceAction.folderPath(of: session(path: "~/switchyard/scratch/s4")) == NSHomeDirectory() + "/switchyard/scratch/s4")
        #expect(WorkspaceAction.folderPath(of: session(path: "/a/b")) == "/a/b")
    }
}
