import Foundation
import Testing
@testable import SwitchyardKit

/// What a connector card and its form say and allow, without any screen. GNOME and KDE use the same cases
/// (docs/superpowers/specs/2026-12-23-connectors-design.md).
struct ConnectorRulesTests {
    private let utc = TimeZone(identifier: "UTC")!
    /// 2026-12-23 16:00:00 UTC
    private let now = Date(timeIntervalSince1970: 1_798_041_600)
    /// The same day, 14:05.
    private var earlier: Date { now.addingTimeInterval(-6900) }

    private func card(_ service: ConnectorService, _ status: ConnectorStatus) -> ConnectorCard {
        ConnectorCard(service, status, now: now, timeZone: utc)
    }

    private func status(_ name: String, _ state: ConnectorState?, set: Bool = true, account: String? = nil, place: String? = nil,
                        problem: String? = nil, missing: [String] = [], workedAt: Date? = nil) -> ConnectorStatus {
        ConnectorStatus(name: name, configured: set, state: state, account: account, place: place, problem: problem, missing: missing, workedAt: workedAt)
    }

    // MARK: Words and buttons per state

    @Test func notSet() {
        let c = card(.jira, status("jira", .notSet, set: false))
        #expect(c.shape == .empty)
        #expect(c.words == "Not connected")
        #expect(c.actions.map(\.title) == ["Connect…"])
    }

    @Test func connected() {
        let c = card(.github, status("github", .connected, account: "sam-example", place: "github.com"))
        #expect(c.shape == .filled)
        #expect(c.words == "Connected as sam-example · github.com")
        #expect(c.actions.map(\.title) == ["Edit", "Disconnect"])
    }

    /// Signed in, and Jira does not accept the query.
    @Test func connectedWithAWrongQuery() {
        let c = card(.jira, status("jira", .connected, account: "Sam", place: "acme.atlassian.net", problem: "The value 'ABX' does not exist for the field 'project'."))
        #expect(c.shape == .warning)
        #expect(c.words == "Connected as Sam · acme.atlassian.net")
        #expect(c.note == "Jira does not accept the query: The value 'ABX' does not exist for the field 'project'.")
        #expect(c.actions.map(\.title) == ["Edit", "Disconnect"])
        #expect(card(.github, status("github", .connected, problem: "x")).note == nil)
        #expect(card(.jira, status("jira", .connected)).note == nil)
    }

    @Test(arguments: [
        (ConnectorService.github, ["repo"], "Connected as sam, but it may not read your private repositories (repo)."),
        (.slack, ["search:read", "todos:read", "reactions:read"],
         "Connected as sam, but it may not read your mentions (search:read), your saved items (todos:read) and your reactions (reactions:read)."),
        (.slack, ["channels:history", "groups:history", "im:history", "mpim:history", "users:read"],
         "Connected as sam, but it may not read messages in public channels (channels:history), messages in private channels (groups:history), direct messages (im:history), group messages (mpim:history) and people's names (users:read)."),
        (.slack, ["channels:later"], "Connected as sam, but it may not read channels:later."),
    ])
    func missingPermissionsInPlainWords(service: ConnectorService, missing: [String], words: String) {
        #expect(card(service, status(service.rawValue, .incomplete, account: "sam", missing: missing)).words == words)
    }

    @Test func theNoticeKindOfCore() throws {
        #expect(try CoreJSON.decoder.decode([NoticeKind].self, from: Data(#"["connector_refused"]"#.utf8)) == [.connectorRefused])
    }

    @Test func theNoticeNamesItsConnector() throws {
        let data = Data(#"{"type":"notice","data":{"kind":"connector_refused","title":"T","body":"b","session_id":null,"connector":"slack"}}"#.utf8)
        let event = try CoreJSON.decoder.decode(Event.self, from: data)
        #expect(event == .notice(kind: .connectorRefused, title: "T", body: "b", sessionId: nil, connector: "slack"))
        #expect(try CoreJSON.decoder.decode(Event.self, from: CoreJSON.encoder.encode(event)) == event)
    }

    @Test func connectedWithoutANameOrPlace() {
        #expect(card(.onepassword, status("onepassword", .connected, place: "3 vaults")).words == "Connected · 3 vaults")
        #expect(card(.slack, status("slack", .connected, account: "sam")).words == "Connected as sam")
        #expect(card(.slack, status("slack", .connected)).words == "Connected")
    }

    @Test func refused() {
        let c = card(.github, status("github", .refused, problem: "GitHub no longer accepts this token."))
        #expect(c.shape == .warning)
        #expect(c.words == "GitHub no longer accepts this token.")
        #expect(c.actions.map(\.title) == ["Replace token", "Disconnect"])
        #expect(card(.slack, status("slack", .refused)).words == "Slack no longer accepts this token.")
    }

    @Test func incomplete() {
        let c = card(.slack, status("slack", .incomplete, account: "sam", missing: ["search:read", "todos:read"]))
        #expect(c.shape == .warning)
        #expect(c.words == "Connected as sam, but it may not read your mentions (search:read) and your saved items (todos:read).")
        #expect(c.actions.map(\.title) == ["Replace token", "Disconnect"])
        #expect(card(.slack, status("slack", .incomplete, missing: ["todos:read"])).words == "Connected, but it may not read your saved items (todos:read).")
    }

    @Test func unreachable() {
        let c = card(.slack, status("slack", .unreachable, workedAt: earlier))
        #expect(c.shape == .warning)
        #expect(c.words == "Slack cannot be reached. Last worked 14:05.")
        #expect(c.actions.map(\.title) == ["Check again", "Edit", "Disconnect"])
        #expect(card(.slack, status("slack", .unreachable)).words == "Slack cannot be reached.")
    }

    @Test func unreachableKeepsWhatCoreSaysAndNamesAnEarlierDay() {
        let c = card(.onepassword, status("onepassword", .unreachable, problem: "The 1Password command line tool (op) is not installed.",
                                          workedAt: earlier.addingTimeInterval(-86_400)))
        #expect(c.words == "The 1Password command line tool (op) is not installed. Last worked 22 Dec, 14:05.")
    }

    @Test func unchecked() {
        let c = card(.jira, status("jira", .unchecked))
        #expect(c.shape == .empty)
        #expect(c.words == "Saved, not checked yet")
        #expect(c.actions.map(\.title) == ["Check now", "Edit", "Disconnect"])
    }

    /// An older Core sends only `is_set`, and cannot check.
    @Test func anOlderCore() {
        let saved = card(.jira, status("jira", nil))
        #expect(saved.shape == .empty)
        #expect(saved.words == "Saved, not checked")
        #expect(saved.actions.map(\.title) == ["Edit"])
        let none = card(.jira, status("jira", nil, set: false))
        #expect(none.words == "Not connected")
        #expect(none.actions.map(\.title) == ["Connect…"])
    }

    @Test func aStateOfANewerCoreReadsAsUnchecked() throws {
        let sent = Data(#"[{"name":"jira","is_set":true,"state":"expiring","account":"Sam","checked_at":"2026-12-23T14:05:00Z","missing":[]}]"#.utf8)
        let read = try CoreJSON.decoder.decode([ConnectorStatus].self, from: sent)
        #expect(read.map(\.state) == [.unchecked])
        #expect(read.first?.account == "Sam" && read.first?.checkedAt != nil)
    }

    // MARK: A pasted token

    @Test(arguments: [
        ("ghp_abc123", "ghp_abc123"),
        ("  ghp_abc123\n", "ghp_abc123"),
        ("ghp_abc\n123", "ghp_abc123"),                       // wrapped in an e-mail or a terminal
        ("ghp_abc \t123\r\n", "ghp_abc123"),
        ("\u{FEFF}ghp_\u{200B}abc\u{2060}123", "ghp_abc123"), // invisible characters of a web page
        ("ghp_abc\u{00A0}123\u{00AD}", "ghp_abc123"),         // no-break space, soft hyphen
        ("\u{202A}xoxp-1-2\u{202C}", "xoxp-1-2"),             // direction marks
        (" \n ", ""),
    ])
    func aTokenLosesWhiteSpaceAndInvisibleCharacters(pasted: String, kept: String) {
        #expect(ConnectorInput.token(pasted) == kept)
    }

    // MARK: A pasted site

    @Test(arguments: [
        ("https://team.atlassian.net/jira/your-work", "team.atlassian.net"),
        ("http://team.atlassian.net", "team.atlassian.net"),
        ("team.atlassian.net/", "team.atlassian.net"),
        ("  TEAM.Atlassian.NET  ", "team.atlassian.net"),
        ("team", "team.atlassian.net"),
        ("team.atlassian.net?x=1#y", "team.atlassian.net"),
        ("https://sam@team.atlassian.net/browse/ABC-1", "team.atlassian.net"),
        ("https://team.atlassian.net@evil.example/x", "evil.example"),   // the host is what follows the @
        ("jira.acme.example:8443/jira", "jira.acme.example:8443"),
        ("team.atlassian.net.", "team.atlassian.net"),
        ("\u{200B}team.atlassian.net\n", "team.atlassian.net"),
        ("", ""),
        ("https://", ""),
    ])
    func aPastedSiteBecomesItsHost(pasted: String, site: String) {
        #expect(ConnectorInput.site(pasted) == site)
    }

    @Test func anEmptiedQueryBecomesTheDefault() {
        #expect(ConnectorInput.jql("  \n") == CoreSettings().jiraJql)
        #expect(ConnectorInput.jql("project = ABC") == "project = ABC")
    }

    @Test func aCountOfTickets() {
        #expect(ConnectorInput.ticketCount(23) == "Finds 23 tickets")
        #expect(ConnectorInput.ticketCount(1) == "Finds 1 ticket")
        #expect(ConnectorInput.ticketCount(0) == "Finds 0 tickets")
    }

    // MARK: The form

    private func filled(_ service: ConnectorService, mode: ConnectorForm.Mode = .connect, saved: Bool = false,
                        site: String = "", email: String = "", token: String = "") -> ConnectorForm {
        var f = ConnectorForm(service, mode: mode, hasSavedToken: saved)
        f.site = site; f.email = email; f.token = token
        return f
    }

    @Test func jiraAsksForThreeThingsAndTheOthersForTheToken() {
        #expect(ConnectorService.jira.fields == [.site, .email, .token])
        for service in [ConnectorService.github, .slack, .onepassword] { #expect(service.fields == [.token]) }
    }

    @Test func theFirstEmptyFieldGetsTheKeyboard() {
        #expect(filled(.jira).firstEmptyField == .site)
        #expect(filled(.jira, site: "team").firstEmptyField == .email)
        #expect(filled(.jira, site: "team", email: "sam@acme.example").firstEmptyField == .token)
        #expect(filled(.github).firstEmptyField == .token)
        #expect(filled(.jira, mode: .replace, saved: true, site: "team.atlassian.net", email: "sam@acme.example").firstEmptyField == .token)
    }

    @Test func whatMayBeSaved() {
        #expect(!filled(.github).canSubmit)
        #expect(filled(.github, token: "ghp_1").canSubmit)
        #expect(!filled(.github, token: " \n").canSubmit)
        #expect(!filled(.jira, token: "t").canSubmit)
        #expect(!filled(.jira, site: "team", email: "  ", token: "t").canSubmit)
        #expect(filled(.jira, site: "team", email: "sam@acme.example", token: "t").canSubmit)
        #expect(!filled(.jira, site: "https://", email: "sam@acme.example", token: "t").canSubmit)
        // Edit keeps the saved token; a new one is needed to connect or to replace.
        #expect(filled(.github, mode: .edit, saved: true).canSubmit)
        #expect(!filled(.github, mode: .edit, saved: false).canSubmit)
        #expect(!filled(.github, mode: .replace, saved: true).canSubmit)
        #expect(filled(.jira, mode: .edit, saved: true, site: "team", email: "sam@acme.example").canSubmit)
    }

    @Test func theWordsOfTheForm() {
        #expect(filled(.jira).title == "Connect Jira")
        #expect(filled(.jira, mode: .edit, saved: true).title == "Edit Jira")
        #expect(filled(.slack, mode: .replace, saved: true).title == "Replace the Slack token")
        #expect(filled(.github, mode: .edit, saved: true).tokenHint == "Leave empty to keep the present token")
        #expect(filled(.github).tokenHint == nil)
        #expect(filled(.github).submitTitle == "Check and save")
        #expect(ConnectorForm(.github, mode: .connect, hasSavedToken: false, checks: false).submitTitle == "Save")
    }

    @Test func whatIsSent() {
        let jira = filled(.jira, site: "https://team.atlassian.net/jira", email: " sam@acme.example ", token: " abc\n")
        #expect(jira.request(unchecked: false) == ConnectorRequest(name: "jira", token: "abc", site: "team.atlassian.net", email: "sam@acme.example", unchecked: false))
        let kept = filled(.github, mode: .edit, saved: true, site: "ignored", email: "ignored")
        #expect(kept.request(unchecked: true) == ConnectorRequest(name: "github", token: nil, site: nil, email: nil, unchecked: true))
    }

    @Test(arguments: [("token", ConnectorService.jira, ConnectorField.token), ("site", .jira, .site), ("email", .jira, .email),
                      ("site", .github, .token), ("something_new", .jira, .token)])
    func anErrorBelongsToAField(sent: String, service: ConnectorService, field: ConnectorField) {
        #expect(service.field(of: sent) == field)
    }

    @Test func aRefusalNeverRepeatsTheToken() {
        #expect(ConnectorInput.withoutToken("Bad token ghp_secret123 was sent", "ghp_secret123") == "Bad token ••• was sent")
        #expect(ConnectorInput.withoutToken("Bad credentials", "") == "Bad credentials")
    }

    @Test func aFormIsNotPrintedWithItsToken() {
        let f = filled(.github, token: "ghp_secret123")
        var printed = "\(f) \(String(reflecting: f)) \(f.request(unchecked: false))"
        dump(f, to: &printed)
        dump(f.request(unchecked: false), to: &printed)
        #expect(!printed.contains("ghp_secret123"))
    }

    @Test func aPastedAddressBecomesTheSiteAtOnceTypingIsLeftAlone() {
        var pasted = ConnectorForm(.jira, mode: .connect, hasSavedToken: false)
        pasted.site = "https://team.atlassian.net/jira/your-work"
        #expect(pasted.site == "team.atlassian.net")
        var typed = ConnectorForm(.jira, mode: .connect, hasSavedToken: false)
        for character in "https://team.a" { typed.site.append(character) }
        #expect(typed.site == "https://team.a")
        typed.normalizeSite()
        #expect(typed.site == "team.a")
    }

    // MARK: Links

    @Test func theLinksOpenWhereTheTokenIsMade() throws {
        #expect(ConnectorService.jira.tokenPage.absoluteString == "https://id.atlassian.com/manage-profile/security/api-tokens")
        #expect(ConnectorService.github.tokenPage.absoluteString == "https://github.com/settings/tokens/new?description=Switchyard&scopes=repo")
        #expect(ConnectorService.onepassword.tokenPage.absoluteString == "https://developer.1password.com/docs/service-accounts/get-started")
        let slack = try #require(URLComponents(url: ConnectorService.slack.tokenPage, resolvingAgainstBaseURL: false))
        #expect(slack.host == "api.slack.com" && slack.path == "/apps")
        #expect(slack.queryItems?.first { $0.name == "new_app" }?.value == "1")
        let manifest = try #require(slack.queryItems?.first { $0.name == "manifest_yaml" }?.value)
        #expect(manifest == "display_information:\n  name: Switchyard\noauth_config:\n  scopes:\n    user:\n      - reactions:read\n      - channels:history\n      - groups:history\n      - im:history\n      - mpim:history\n      - users:read\n      - channels:read\n      - groups:read\n      - im:read\n      - mpim:read\n      - chat:write\n")
        // Sent encoded: a bare colon, line break or space would not arrive as written.
        #expect(!ConnectorService.slack.tokenPage.absoluteString.contains("reactions:read"))
    }

    // MARK: Inbox

    @Test func theInboxNamesEverySourceWithAProblemThatIsOn() {
        let connectors = [
            status("jira", .connected, account: "Sam", problem: "The value 'ABX' does not exist for the field 'project'."),
            status("github", .refused, problem: "GitHub no longer accepts this token."),
            status("slack", .incomplete, account: "sam", missing: ["todos:read"]),
            status("onepassword", .refused),
        ]
        let rows = SourceProblem.all(connectors, enabled: [.jira, .github, .slack], now: now, timeZone: utc)
        #expect(rows.map(\.service) == [.jira, .github, .slack])
        #expect(rows.map(\.words) == ["Jira does not accept the query: The value 'ABX' does not exist for the field 'project'.",
                                      "GitHub no longer accepts this token.", "Connected as sam, but it may not read your saved items (todos:read)."])
        #expect(rows.map(\.button) == ["Open Jira settings", "Open GitHub settings", "Open Slack settings"])
        #expect(SourceProblem.all(connectors, enabled: [.slack], now: now).map(\.service) == [.slack])
    }

    @Test func aRowNamesItsServiceOnce() {
        let line = { SourceProblem(service: .github, words: $0).line }
        #expect(line("GitHub no longer accepts this token.") == "GitHub no longer accepts this token.")
        #expect(line("Connected as sam, but it may not read repo.") == "GitHub: Connected as sam, but it may not read repo.")
    }

    @Test(arguments: [ConnectorState.notSet, .connected, .unreachable, .unchecked])
    func theseStatesPutNoRowInTheInbox(state: ConnectorState) {
        #expect(SourceProblem.all([status("github", state)], enabled: [.github], now: now).isEmpty)
    }

    // MARK: Colours

    /// Words and shapes must read on the grouped form and on the Inbox, in light and in dark.
    @Test(arguments: ConnectorPalette.inks)
    func everyInkReadsOnEveryBackground(ink: ConnectorPalette.Ink) {
        for background in ConnectorPalette.lightBackgrounds { #expect(ConnectorPalette.contrast(ink.light, background) >= 4.5, "\(ink.name) light") }
        for background in ConnectorPalette.darkBackgrounds { #expect(ConnectorPalette.contrast(ink.dark, background) >= 4.5, "\(ink.name) dark") }
    }

    @Test func contrastIsAsWcagCountsIt() {
        #expect(abs(ConnectorPalette.contrast(0x000000, 0xFFFFFF) - 21) < 0.01)
        #expect(abs(ConnectorPalette.contrast(0x777777, 0xFFFFFF) - 4.48) < 0.01)
    }

    // MARK: Settings

    @Test func onlyWhatTheOwnerChangedIsSent() {
        var stored = CoreSettings()
        stored.jiraBaseUrl = "https://old.atlassian.net"; stored.jiraEmail = "old@acme.example"
        var draft = stored
        #expect(draft.changes(from: stored).isEmpty)
        draft.pollIntervalSeconds = 60
        #expect(Set(draft.changes(from: stored).keys) == ["poll_interval_seconds"])
    }

    /// Settings changed elsewhere (a connect, another app) reach an open draft, except where the owner edited it.
    @Test func aDraftTakesOverWhatChangedElsewhere() {
        var old = CoreSettings()
        old.jiraBaseUrl = "https://old.atlassian.net"; old.enabledSources = [.github]
        var draft = old
        draft.jiraJql = "project = ABC"
        draft.enabledSources = [.github, .slack]                    // the owner turned Slack on
        var new = old
        new.jiraBaseUrl = "https://new.atlassian.net"; new.jiraEmail = "sam@acme.example"
        new.enabledSources = [.jira]                                // Jira connected, GitHub disconnected
        let merged = draft.rebased(from: old, onto: new)
        #expect(merged.jiraBaseUrl == "https://new.atlassian.net" && merged.jiraEmail == "sam@acme.example")
        #expect(merged.jiraJql == "project = ABC")
        #expect(Set(merged.enabledSources) == [.jira, .slack])
        #expect(Set(merged.changes(from: new).keys) == ["jira_jql", "enabled_sources"])
    }
}
