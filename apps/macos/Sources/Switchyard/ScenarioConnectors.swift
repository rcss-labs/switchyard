import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of the connector cards, their form and the Inbox row, against the fake Core. The window is this run's
/// own and lies outside every screen, so it never takes the keyboard. scripts/shoot-connectors.sh runs it.
@MainActor
enum ConnectorTour {
    static func run(model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.2) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded { await wait(0.1) }

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1500, height: 900), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []     // the pictures have the size set here, not the size of a long list
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1500, height: 900))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        await wait()

        func size(_ width: CGFloat, _ height: CGFloat) async { window.setContentSize(NSSize(width: width, height: height)); await wait(0.5) }
        func shot(_ name: String) async {
            await wait()
            Snapshotter.shoot(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }
        // The page asks Core for the cards when it appears, so the made-up states are set after that.
        func pane(_ name: String) async { UserDefaults.standard.set(name, forKey: "settings.pane"); store.route = .settings; await wait() }
        func entry(_ name: String, _ state: ConnectorState, account: String? = nil, place: String? = nil, problem: String? = nil, missing: [String] = []) -> ConnectorStatus {
            ConnectorStatus(name: name, configured: state != .notSet, state: state, account: account, place: place, problem: problem, missing: missing,
                            workedAt: state == .unreachable ? Date().addingTimeInterval(-5400) : nil)
        }
        /// Every list keeps the AWS card connected, unless it says otherwise.
        func preview(_ list: [ConnectorStatus]) {
            store.previewConnectors(list.contains { $0.name == "aws" } ? list : list + [entry("aws", .connected)])
        }
        let jira = entry("jira", .connected, account: "Sam Example", place: "acme.atlassian.net")
        let github = entry("github", .connected, account: "sam-example", place: "github.com")
        let slack = entry("slack", .connected, account: "sam", place: "Acme workspace")
        let onePassword = entry("onepassword", .connected, account: "service account", place: "3 vaults")
        let yumdrake = entry("yumdrake", .connected, account: "Sam Example", place: "yum.acme.example")
        let yumdrakeAgents = ConnectorStatus(name: "yumdrake_agents", configured: true, state: .connected, account: "switchyard-agents",
                                             place: "yum.acme.example", access: .readOnly, cliMissing: true)

        await pane("Sources")
        preview([jira, entry("github", .notSet), entry("slack", .unreachable), onePassword])
        await shot("sources-connected-notset-unreachable")
        preview([entry("jira", .refused, problem: "Jira no longer accepts this email and token."),
                                 entry("github", .unchecked), entry("slack", .incomplete, account: "sam", missing: ["channels:history", "users:read"]), onePassword])
        await shot("sources-refused-unchecked-incomplete")
        preview([jira, github, slack, onePassword, yumdrake, yumdrakeAgents])
        await shot("sources-yumdrake")
        await size(1000, 900)
        await shot("sources-yumdrake-narrow")
        await size(1500, 900)
        store.openConnectorForm(.yumdrake)
        await shot("form-yumdrake")
        store.closeConnectorForm()
        await wait(0.8)
        await size(1000, 900)
        await shot("sources-narrow")
        await size(1500, 900)

        // The AWS card is the last one of the page: its lower half is at the end of the scroll.
        func toEnd() {
            func scrolls(_ view: NSView) -> [NSScrollView] { ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrolls) }
            let pages = window.contentView.map(scrolls)?.filter { $0.frame.width > 600 } ?? []
            guard let document = pages.compactMap(\.documentView).max(by: { $0.frame.height < $1.frame.height }) else { return }
            document.scroll(NSPoint(x: 0, y: document.isFlipped ? document.frame.height : 0))
        }
        // The whole page from its top, also what a screen is too low for.
        func wholePage(_ name: String) async {
            // Every card as it is with everything connected: the two columns are judged by their heights.
            preview([jira, github, slack, onePassword, yumdrake, yumdrakeAgents])
            await wait()
            func scrolls(_ view: NSView) -> [NSScrollView] { ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrolls) }
            let pages = window.contentView.map(scrolls)?.filter { $0.frame.width > 600 } ?? []
            guard let document = pages.compactMap(\.documentView).max(by: { $0.frame.height < $1.frame.height }) else { return }
            Snapshotter.write(document, to: "\(dir)/\(name).png")
        }
        // Typed as the owner would, so that the page itself refuses it.
        func typeAmount(_ text: String, leave: Bool) async {
            func fields(_ view: NSView) -> [NSTextField] {
                if let field = view as? NSTextField, field.isEditable { return [field] }
                return view.subviews.flatMap(fields)
            }
            let all = window.contentView.map(fields) ?? []
            guard let field = all.first(where: { $0.stringValue == "5" || $0.stringValue == "1.000" }), window.makeFirstResponder(field),
                  let editor = window.firstResponder as? NSTextView else { print("no amount field"); return }
            editor.selectAll(nil)
            editor.insertText(text, replacementRange: editor.selectedRange())
            await wait(0.5)
            if leave { window.makeFirstResponder(nil) }
        }
        await awsCard(store: store, pane: pane, size: size, shot: shot, preview: preview, toEnd: toEnd, wholePage: wholePage, typeAmount: typeAmount)

        await pane("Credentials")
        preview([jira, github, slack, onePassword])
        await shot("credentials-1password-connected")
        preview([jira, github, slack, entry("onepassword", .notSet)])
        await shot("credentials-1password-notset")

        // The form, in the states an owner meets.
        await pane("Sources")
        preview([entry("jira", .notSet), github, entry("slack", .notSet), onePassword])
        await wait()
        func open(_ service: ConnectorService, _ fill: (ConnectorFormModel) -> Void = { _ in }) async -> ConnectorFormModel? {
            store.closeConnectorForm()
            await wait(0.8)
            store.openConnectorForm(service)
            guard let form = store.connectorForm else { return nil }
            form.form.site = ""
            form.form.email = ""
            await wait(0.8)
            fill(form)
            return form
        }
        func jiraFilled(_ token: String, site: String = "https://acme.atlassian.net/jira/your-work") -> (ConnectorFormModel) -> Void {
            { $0.form.site = site; $0.form.email = "sam@acme.example"; $0.form.token = token }
        }
        _ = await open(.jira)
        await shot("form-jira-empty")
        _ = await open(.jira, jiraFilled("made-up-token-1234567890"))
        await shot("form-jira-filled")
        if let form = await open(.jira, jiraFilled("slow-made-up-token")) {
            Task { await form.submit() }
            await shot("form-jira-checking")
        }
        for (name, token, site) in [("form-jira-refused-token", "bad-made-up-token", "acme.atlassian.net"),
                                    ("form-jira-refused-site", "made-up-token", "nosuch.atlassian.net"),
                                    ("form-jira-unreachable", "offline-made-up-token", "acme.atlassian.net")] {
            if let form = await open(.jira, jiraFilled(token, site: site)) {
                await form.submit()
                await shot(name)
            }
        }
        _ = await open(.slack)
        await shot("form-slack-empty")
        if let form = await open(.slack, { $0.form.token = "xoxb-bad-made-up" }) {
            await form.submit()
            await shot("form-slack-bot-token")
        }
        store.closeConnectorForm()
        preview([jira, entry("github", .refused, problem: "GitHub no longer accepts this token."), slack, onePassword])
        await wait()
        _ = await open(.github)
        await shot("form-github-replace")
        store.closeConnectorForm()
        preview([jira, entry("github", .notSet), slack, entry("onepassword", .notSet)])
        await wait()
        _ = await open(.github)
        await shot("form-github-empty")
        _ = await open(.onepassword)
        await shot("form-1password-empty")
        // As the owner gets it: site and email from the settings, the keyboard on the empty token.
        var settings = store.settings
        settings.jiraBaseUrl = "https://acme.atlassian.net"
        settings.jiraEmail = "sam@acme.example"
        _ = await store.saveSettings(settings)
        store.closeConnectorForm()
        preview([jira, github, slack, onePassword])
        await wait()
        store.openConnectorForm(.jira)
        await shot("form-jira-edit")
        store.closeConnectorForm()
        await wait()

        await credentialEditors(model: model, dir: dir, wait: wait)

        // Jira's query. The fake Core answers by the words of the query.
        preview([jira, github, slack, onePassword])
        await store.jqlTest.run("assignee = currentUser() AND statusCategory != Done")
        await shot("jql-count")
        await store.jqlTest.run("assignee === me")
        await shot("jql-error")
        store.jqlTest.edited()

        store.route = .inbox
        await wait(2)
        preview([entry("jira", .connected, account: "Sam Example", place: "acme.atlassian.net", problem: "The value 'ABX' does not exist for the field 'project'."),
                                 entry("github", .refused, problem: "GitHub no longer accepts this token."),
                                 entry("slack", .incomplete, account: "sam", missing: ["users:read"]), onePassword])
        await shot("inbox-problem-rows")
        let marked = store.connectors
        await pane("Sources")
        preview(marked)
        await shot("sources-wrong-query")
        store.route = .inbox
        await wait(2)
        preview([jira, entry("github", .refused, problem: "GitHub no longer accepts this token."), slack, onePassword])
        store.searchText = "zzzz"
        await shot("inbox-empty-with-problem")
        store.searchText = ""
        store.chooseInboxItem("i13")
        await shot("inbox-yumdrake-run")
        await size(1000, 620)
        await shot("inbox-yumdrake-run-narrow")
        store.route = .settings
        store.focusedConnector = .slack
        await shot("sources-opened-from-inbox-slack")
        AppQuit.request()
    }

    /// The AWS card: connected, not connected, without a profile, with an expired login, and with many long names.
    private static func awsCard(store: AppStore, pane: (String) async -> Void, size: (CGFloat, CGFloat) async -> Void,
                                shot: (String) async -> Void, preview: ([ConnectorStatus]) -> Void, toEnd: () -> Void,
                                wholePage: (String) async -> Void, typeAmount: (String, Bool) async -> Void) async {
        await pane("Sources")
        await size(1500, 1500)
        guard let four = store.aws.profiles else { return }
        func show(_ name: String, _ state: ConnectorState, _ profiles: [AwsProfile], problem: String? = nil, command: String? = nil) async {
            var list = four
            list.profiles = profiles
            preview([ConnectorStatus(name: "aws", configured: state != .notSet, state: state, problem: problem, command: command)])
            store.aws.preview(list)
            store.focusedConnector = .aws
            await shot(name)
        }
        func end(_ name: String) async {
            toEnd()
            await shot(name)
        }
        await show("aws-connected", .connected, four.profiles)
        await end("aws-connected-end")
        await wholePage("aws-sources-page")
        await typeAmount("1.000", false)
        await end("aws-bad-amount")
        await typeAmount("5", true)
        preview([ConnectorStatus(name: "aws", configured: false, state: .notSet)])
        store.aws.preview(four, failure: AwsFailure(words: "The SSO login is expired.", command: "aws sso login --profile production"))
        store.focusedConnector = .aws
        await shot("aws-connect-failed")
        store.aws.preview(four)
        await show("aws-not-connected", .notSet, four.profiles)
        await show("aws-no-profile", .notSet, [])
        let command = "aws sso login --profile staging"
        var expired = four.profiles
        for i in expired.indices where expired[i].name == "staging" { (expired[i].problem, expired[i].command) = ("The SSO login is expired.", command) }
        await show("aws-expired-login", .connected, expired)
        let long = "platform-observability-production-readonly-eu-central-60ltrs"
        let many = [AwsProfile(name: long, accountId: "111111111111", on: true, problem: "The SSO login is expired.", command: "aws sso login --profile \(long)"),
                    AwsProfile(name: long + "-admin", accountId: "111111111111", on: false, sameAs: long)]
            + (1...10).map { AwsProfile(name: "team-\($0)", accountId: "222222222222", on: $0 == 1) }
        await show("aws-twelve-long-names", .connected, many)
        await size(1000, 1500)
        await show("aws-twelve-long-names-narrow", .connected, many)
        await size(1000, 620)
        await show("aws-smallest-window", .connected, expired)
        await size(1500, 900)
        // No tag, and costs asked only of a profile that is off.
        let stored = store.settings
        var bare = stored
        bare.aws?.tagKey = ""
        bare.aws?.costProfiles = ["sandbox"]
        if await store.saveSettings(bare) {
            await show("aws-no-tag", .connected, four.profiles)
            await end("aws-no-tag-end")
            _ = await store.saveSettings(stored)
        }
        // A save reads the profiles again on its own: let that end first.
        try? await Task.sleep(for: .seconds(1))
        store.aws.preview(four, unanswered: true)
        store.focusedConnector = .aws
        await shot("aws-no-answer")
        store.aws.preview(four)
    }

    /// The editor of a value under Credentials, in a window of its own that is outside every screen too.
    private static func credentialEditors(model: AppModel, dir: String, wait: (Double) async -> Void) async {
        func editor(_ name: String, _ fill: (inout CredentialForm) -> Void, isNew: Bool = true, value: String? = nil, show: Bool = false) async {
            var form = CredentialForm()
            fill(&form)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 540, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentViewController = NSHostingController(rootView: CredentialEditor(form: form, isNew: isNew).environment(model.store).environment(model))
            window.orderFrontRegardless()
            window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
            await wait(1)
            func fields(_ view: NSView) -> [NSTextField] {
                if let field = view as? NSTextField, field.isEditable { return [field] }
                return view.subviews.flatMap(fields)
            }
            if let value, let secure = window.contentView.map(fields)?.first(where: { $0 is NSSecureTextField }), window.makeFirstResponder(secure),
               let text = window.firstResponder as? NSTextView {
                text.insertText(value, replacementRange: text.selectedRange())
                await wait(0.5)
                if show {
                    let frame = secure.convert(secure.bounds, to: nil)
                    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                        if let event = NSEvent.mouseEvent(with: type, location: NSPoint(x: frame.maxX + 32, y: frame.midY), modifierFlags: [],
                                                          timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                                          context: nil, eventNumber: 0, clickCount: 1, pressure: 1) { NSApp.sendEvent(event) }
                    }
                }
            }
            await wait(1)
            Snapshotter.shoot(window, to: "\(dir)/\(name).png")
            window.close()
        }
        await editor("credential-new", { $0.binding.kind = .keychain })
        await editor("credential-value-hidden", { $0.binding.kind = .keychain; $0.binding.name = "deploy-key"; $0.binding.envVar = "DEPLOY_KEY" },
                     value: "made-up-value-123456")
        await editor("credential-value-shown", { $0.binding.kind = .keychain; $0.binding.name = "deploy-key"; $0.binding.envVar = "DEPLOY_KEY" },
                     value: "-----BEGIN MADE UP KEY-----\nbm90IGEgcmVhbCBrZXk=\n-----END MADE UP KEY-----", show: true)
        await editor("credential-aws-role", {
            $0.binding.kind = .awsRole; $0.binding.name = "aws-dev-readonly"
            $0.binding.reference = "arn:aws:iam::111111111111:role/agent-readonly"
        }, isNew: false)
    }
}
