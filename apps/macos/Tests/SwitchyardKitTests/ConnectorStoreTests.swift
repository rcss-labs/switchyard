import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Connecting, checking and disconnecting against the fake Core. The review focus of the plan that is the app's:
/// cancel during a check, a check that hangs, a Core restart, two apps open at once.
@MainActor @Suite(.serialized) struct ConnectorStoreTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private func form(_ store: AppStore, _ service: ConnectorService, token: String = "good-made-up-token") throws -> ConnectorFormModel {
        store.openConnectorForm(service)
        let model = try #require(store.connectorForm)
        if service == .jira { model.form.site = "https://acme.atlassian.net/jira/your-work"; model.form.email = "sam@acme.example" }
        model.form.token = token
        return model
    }

    private func sent(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    // MARK: Yumdrake

    private func yumdrakeForm(_ store: AppStore, token: String, agents: String) throws -> ConnectorFormModel {
        store.openConnectorForm(.yumdrake)
        let model = try #require(store.connectorForm)
        model.form.site = "https://yum.acme.example/runs/4"
        model.form.token = token
        model.form.agentsToken = agents
        return model
    }

    @Test func yumdrakeIsConnectedWithTwoCalls() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "theirs-made-up")
        await model.submit()
        #expect(model.finished && model.form.token.isEmpty && model.form.agentsToken.isEmpty)
        #expect(sent(server, "connectors.connect") == 2)
        #expect(store.connector("yumdrake")?.state == .connected)
        #expect(store.connector("yumdrake_agents")?.access == .readOnly)
        #expect(store.settings.yumdrakeUrl == "https://yum.acme.example")
        #expect(store.settings.enabledSources.contains(.yumdrake))
        // The form opens again with the address that is stored.
        store.openConnectorForm(.yumdrakeAgents)
        #expect(store.connectorForm?.form.site == "https://yum.acme.example")
        #expect(store.connectorForm?.form.mode == .edit)
    }

    @Test func aRefusedAgentsTokenSaysWhichLoginAndKeepsWhatWasTyped() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "bad-made-up")
        await model.submit()
        #expect(!model.finished)
        #expect(model.failure == .field(.agentsToken, "Agents: Yumdrake did not accept this token."))
        #expect(model.form.token == "mine-made-up" && model.form.agentsToken == "bad-made-up")
        #expect(store.connector("yumdrake")?.state == .connected)
        #expect(store.connector("yumdrake_agents")?.state == .notSet)
        // The owner's login is not sent a second time.
        model.form.agentsToken = "theirs-made-up"
        await model.submit()
        #expect(model.finished)
        #expect(sent(server, "connectors.connect") == 3)
    }

    @Test func aRefusedOwnersTokenSendsNothingMore() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "bad-made-up", agents: "theirs-made-up")
        await model.submit()
        #expect(model.failure == .field(.token, "Inbox: Yumdrake did not accept this token."))
        #expect(sent(server, "connectors.connect") == 1)
        #expect(model.form.agentsToken == "theirs-made-up")
    }

    @Test func aNewServerNeedsEverySavedTokenBeforeTheSaveIsDone() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await (try yumdrakeForm(store, token: "mine-made-up", agents: "theirs-made-up")).submit()
        store.openConnectorForm(.yumdrake)
        let model = try #require(store.connectorForm)
        model.form.site = "https://other.acme.example"
        model.form.token = "mine-made-up"
        await model.submit()
        #expect(!model.finished)
        #expect(model.failure == .field(.agentsToken, "Agents: Enter this token again for the new server"))
        #expect(sent(server, "connectors.connect") == 3)
        #expect(await waitUntil { store.connector("yumdrake_agents")?.state == .unchecked })
        model.form.agentsToken = "theirs-made-up"
        await model.submit()
        #expect(model.finished)
        #expect(sent(server, "connectors.connect") == 4)
    }

    @Test func theFakeCoreRefusesASavedTokenAtAnotherServer() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await (try yumdrakeForm(store, token: "mine-made-up", agents: "")).submit()
        await #expect(throws: CoreError.self) {
            _ = try await store.client.connectService(ConnectorRequest(name: "yumdrake", token: nil, site: "https://other.acme.example", email: nil, unchecked: false))
        }
        #expect(server.state.settings.yumdrakeUrl == "https://yum.acme.example")
    }

    /// Core took the owner's token for another server since, or another token: it is sent again.
    @Test func goingBackToAServerSendsTheOwnersTokenAgain() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "bad-made-up")
        await model.submit()
        model.form.site = "https://other.acme.example"
        await model.submit()
        #expect(server.state.settings.yumdrakeUrl == "https://other.acme.example")
        model.form.site = "https://yum.acme.example"
        model.form.agentsToken = "theirs-made-up"
        await model.submit()
        #expect(model.finished)
        #expect(sent(server, "connectors.connect") == 6)
        #expect(server.state.settings.yumdrakeUrl == "https://yum.acme.example")
        #expect(model.taken.isEmpty)
    }

    @Test func goingBackToATokenSendsItAgain() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "first-made-up", agents: "bad-made-up")
        await model.submit()
        model.form.token = "second-made-up"
        await model.submit()
        model.form.token = "first-made-up"
        model.form.agentsToken = "theirs-made-up"
        await model.submit()
        #expect(model.finished)
        #expect(sent(server, "connectors.connect") == 6)
    }

    /// Core holds the owner's token for the new server after half a move, so it is the old one that now needs it.
    @Test func afterHalfAMoveTheOldServerNeedsTheTokenThatMoved() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await (try yumdrakeForm(store, token: "mine-made-up", agents: "theirs-made-up")).submit()
        store.openConnectorForm(.yumdrake)
        let model = try #require(store.connectorForm)
        model.form.site = "https://other.acme.example"
        model.form.token = "mine-made-up"
        await model.submit()
        model.form.token = ""
        model.form.site = "https://yum.acme.example"
        #expect(model.form.hint(for: .token) == ConnectorForm.enterAgainWords)
        #expect(model.form.hint(for: .agentsToken) == "Leave empty to keep the present token")
        #expect(model.form.missingAtNewServer == .token)
        #expect(!model.form.canSubmit)
    }

    /// Core has the owner's token after half a first connect, so the field may be left empty as its hint says.
    @Test func aLoginTakenInThisFormNeedsItsTokenNoMore() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "bad-made-up")
        #expect(model.form.mode == .connect)
        await model.submit()
        model.form.token = ""
        #expect(model.form.hint(for: .token) == "Leave empty to keep the present token")
        #expect(model.form.canSubmit)
        model.form.agentsToken = "theirs-made-up"
        await model.submit()
        #expect(model.finished)
        #expect(sent(server, "connectors.connect") == 3)
    }

    /// Core keeps a token it does not send, and says why on a login that looks saved.
    @Test func aSavedTokenWithAProblemIsAskedForAgain() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await (try yumdrakeForm(store, token: "mine-made-up", agents: "theirs-made-up")).submit()
        var stale = FakeCoreState.entry("yumdrake", .unchecked)
        stale.problem = "Enter the token again: it was given for another server."
        store.previewConnectors([stale, FakeCoreState.entry("yumdrake_agents", .connected)])
        for pressed in [ConnectorService.yumdrake, .yumdrakeAgents] {
            store.openConnectorForm(pressed)
            let model = try #require(store.connectorForm)
            #expect(model.form.hint(for: .token) == ConnectorForm.enterAgainWords)
            #expect(model.form.hint(for: .agentsToken) == "Leave empty to keep the present token")
            #expect(!model.form.canSubmit)
            model.form.token = "mine-made-up"
            #expect(model.form.canSubmit)
        }
    }

    /// The other login having been taken is no token for the one the form was opened for.
    @Test func theUnsavedPressedLoginStillNeedsItsToken() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        store.openConnectorForm(.yumdrakeAgents)
        let model = try #require(store.connectorForm)
        model.form.site = "https://yum.acme.example"
        model.form.token = "mine-made-up"
        model.form.agentsToken = "bad-made-up"
        await model.submit()
        #expect(model.taken["yumdrake"] != nil && model.taken["yumdrake_agents"] == nil)
        model.form.agentsToken = ""
        #expect(!model.form.canSubmit)
        model.form.token = ""
        #expect(!model.form.canSubmit)
    }

    @Test func aClosedFormHoldsNoToken() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "bad-made-up")
        await model.submit()
        #expect(!model.taken.isEmpty)
        model.close()
        #expect(model.taken.isEmpty && model.form.token.isEmpty && model.form.agentsToken.isEmpty)
    }

    @Test func connectOnALineOpensAConnectForm() async throws {
        let (server, store) = try await loaded { $0.setConnector("yumdrake", .connected); $0.setConnector("yumdrake_agents", .notSet) }
        defer { store.stop(); server.stop() }
        store.openConnectorForm(.yumdrakeAgents)
        #expect(store.connectorForm?.form.mode == .connect)
        #expect(store.connectorForm?.form.title == "Connect Yumdrake")
        store.openConnectorForm(.yumdrake)
        #expect(store.connectorForm?.form.mode == .edit)
    }

    @Test func anAddressThatIsNoneIsSaidAndNothingIsSent() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try yumdrakeForm(store, token: "mine-made-up", agents: "")
        model.form.site = "http://yum.acme.example"
        await model.submit()
        #expect(model.failure == .field(.site, "Use an https address. http works only for localhost."))
        #expect(!model.finished && model.form.token == "mine-made-up" && model.refusals == 1)
        #expect(sent(server, "connectors.connect") == 0)
    }

    @Test func eachYumdrakeLoginIsDisconnectedByItself() async throws {
        let (server, store) = try await loaded { $0.setConnector("yumdrake", .connected); $0.setConnector("yumdrake_agents", .connected) }
        defer { store.stop(); server.stop() }
        let mine = store.disconnectQuestion(.yumdrake), agents = store.disconnectQuestion(.yumdrakeAgents)
        #expect(mine.title == "Disconnect Yumdrake (Inbox)?")
        #expect(mine.message == "Your token is deleted and failed runs leave the Inbox. Agents keep their own login.")
        #expect(agents.title == "Disconnect Yumdrake (Agents)?")
        #expect(agents.message == "The agents' token is deleted. Agents that are started or resumed from now on do not get it. The Inbox stays.")
        await store.disconnectConnector(.yumdrakeAgents)
        #expect(store.connector("yumdrake_agents")?.state == .notSet)
        #expect(store.connector("yumdrake")?.state == .connected)
    }

    @Test func theSwitchForTellingAgentsIsSavedAndReadBack() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        var draft = store.settings
        #expect(draft.teachOpenAgents == true)
        draft.teachOpenAgents = false
        #expect(await store.saveSettings(draft))
        #expect(server.state.settings.teachOpenAgents == false)
        #expect(try await store.client.getSettings().teachOpenAgents == false)
    }

    @Test func connectingChecksSavesAndTakesOverTheSettings() async throws {
        let (server, store) = try await loaded { $0.setConnector("jira", .notSet) }
        defer { store.stop(); server.stop() }
        let model = try form(store, .jira)
        await model.submit()
        #expect(model.finished)
        #expect(model.form.token.isEmpty)
        #expect(store.connector("jira")?.state == .connected)
        #expect(store.settings.jiraBaseUrl == "https://acme.atlassian.net")
        #expect(store.settings.jiraEmail == "sam@acme.example")
        #expect(store.settings.enabledSources.contains(.jira))
    }

    @Test(arguments: [("bad-made-up", ConnectorField.token), ("good", .site)])
    func aRefusalStaysUnderItsFieldAndKeepsWhatWasTyped(token: String, field: ConnectorField) async throws {
        let (server, store) = try await loaded { $0.setConnector("jira", .notSet) }
        defer { store.stop(); server.stop() }
        let model = try form(store, .jira, token: token)
        if field == .site { model.form.site = "nosuch" }
        await model.submit()
        #expect(!model.finished)
        guard case .field(let where_, let words) = model.failure else { Issue.record("\(String(describing: model.failure))"); return }
        #expect(where_ == field && !words.isEmpty)
        #expect(model.form.token == token && !model.form.email.isEmpty)
        #expect(!model.offersUnchecked)
        #expect(store.connector("jira")?.state == .notSet)
        #expect(store.settings.jiraEmail != "sam@acme.example")
        // Another try after an edit: the old words go away.
        model.form.token = token + "2"
        #expect(model.failure == nil)
    }

    @Test func onlyAnUnreachableServiceOffersSavingWithoutChecking() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try form(store, .slack, token: "offline-made-up")
        await model.submit()
        #expect(model.offersUnchecked)
        guard case .unreachable = model.failure else { Issue.record("\(String(describing: model.failure))"); return }
        await model.submit(unchecked: true)
        #expect(model.finished)
        #expect(store.connector("slack")?.state == .unchecked)
    }

    @Test func missingPermissionsAreSavedAsIncomplete() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = try form(store, .slack, token: "limited-made-up")
        await model.submit()
        #expect(model.finished)
        #expect(store.connector("slack")?.state == .incomplete)
        #expect(store.connector("slack")?.missing.isEmpty == false)
        #expect(store.sourceProblems.map(\.service) == [.slack])
    }

    @Test func aSecondReturnWhileCheckingSendsNothingMore() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.connect": .milliseconds(300)]
        let model = try form(store, .github)
        let first = Task { await model.submit() }
        #expect(await waitUntil { model.checking })
        await model.submit()
        await first.value
        #expect(sent(server, "connectors.connect") == 1)
    }

    /// The answer is about what was sent, so the fields do not change under it.
    @Test func nothingCanBeChangedDuringACheck() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.connect": .milliseconds(300)]
        let model = try form(store, .github, token: "bad-made-up")
        let running = Task { await model.submit() }
        #expect(await waitUntil { model.checking })
        model.form.token = "something-else"
        #expect(model.form.token == "bad-made-up")
        await running.value
        #expect(model.form.token == "bad-made-up")
    }

    /// Cancel, then the answer: nothing on screen changes, neither for this form nor for the next one.
    @Test(arguments: ["good-made-up", "bad-made-up"])
    func anAnswerAfterCancelChangesNothing(token: String) async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.connect": .milliseconds(300)]
        server.state.silentConnectors = true        // no event: only the answer could change the card
        let before = store.connector("github")
        let model = try form(store, .github, token: token)
        let running = Task { await model.submit() }
        #expect(await waitUntil { model.checking })
        store.closeConnectorForm()
        #expect(model.form.token.isEmpty)
        let next = try form(store, .slack, token: "typed-for-slack")
        await running.value
        #expect(!model.finished && model.failure == nil)
        #expect(store.connector("github") == before)
        #expect(store.connectorForm === next)
        #expect(next.failure == nil && !next.finished && next.form.token == "typed-for-slack")
    }

    /// Core has no call to cancel with: closing the connection of the check is how it is told.
    @Test func cancelClosesTheConnectionOfTheCheckAndNothingIsSaved() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.connect": .milliseconds(400)]
        let before = store.connector("github")
        let model = try form(store, .github)
        let running = Task { await model.submit() }
        #expect(await waitUntil { server.receivedMethods.contains("connectors.connect") })
        #expect(server.clientCount == 2, "the check has a connection of its own")
        store.closeConnectorForm()
        #expect(await waitUntil { server.clientCount == 1 })
        await running.value
        try await Task.sleep(for: .milliseconds(600))
        #expect(server.state.connectors.first { $0.name == "github" }?.state == .notSet)
        #expect(store.connector("github") == before)
        #expect(store.connection == .connected)
    }

    @Test func aFinishedCheckLeavesNoConnectionBehind() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        try await form(store, .github).submit()
        try await form(store, .github, token: "bad-made-up").submit()
        #expect(await waitUntil { server.clientCount == 1 })
    }

    /// A check that hangs ends with a message; the form stays usable and nothing typed is lost.
    @Test func aCheckThatHangs() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, policy: ReconnectPolicy(initialDelay: .milliseconds(50), requestTimeout: .seconds(1)))
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        server.delays = ["connectors.connect": .seconds(30)]
        let model = try form(store, .github)
        await model.submit()
        guard case .other(let words) = model.failure else { Issue.record("\(String(describing: model.failure))"); return }
        #expect(!words.isEmpty && !model.checking && !model.offersUnchecked)
        #expect(model.form.token == "good-made-up-token")
    }

    @Test func coreRestartsDuringACheck() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.connect": .seconds(30)]
        let model = try form(store, .github)
        let running = Task { await model.submit() }
        #expect(await waitUntil { server.receivedMethods.contains("connectors.connect") })
        server.dropClients()
        await running.value
        #expect(!model.checking && model.failure != nil && model.form.token == "good-made-up-token")
        #expect(await waitUntil { store.connection == .connected })
        server.delays = [:]
        await model.submit()
        #expect(model.finished)
    }

    @Test func anotherAppConnectsAndThisOneShowsIt() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let other = CoreClient(socketPath: server.socketPath, policy: fastPolicy)
        await other.start(); defer { Task { await other.stop() } }
        _ = await other.states.first { $0 == .connected }
        _ = try await other.connectService(ConnectorRequest(name: "jira", token: "good", site: "other.atlassian.net", email: "alex@acme.example", unchecked: false))
        #expect(await waitUntil { store.settings.jiraEmail == "alex@acme.example" && store.connector("jira")?.account != nil })
        _ = try await other.disconnectService("jira")
        #expect(await waitUntil { store.connector("jira")?.state == .notSet })
    }

    /// The last contract point: settings saved by an app that read them before a connect keep the new site and email.
    @Test func savingOtherSettingsDoesNotPutAnOldSiteBack() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.state.silentConnectors = true
        var draft = store.settings
        // Behind this app's back.
        server.state.setJira(site: "https://new.atlassian.net", email: "new@acme.example")
        draft.pollIntervalSeconds = 60
        #expect(await store.saveSettings(draft))
        #expect(server.state.settings.jiraBaseUrl == "https://new.atlassian.net")
        #expect(server.state.settings.jiraEmail == "new@acme.example")
        #expect(server.state.settings.pollIntervalSeconds == 60)
        let keys = server.state.savedSettingsKeys.last ?? []
        #expect(!keys.contains("jira_base_url") && !keys.contains("jira_email"))
    }

    /// An event can be late or missing, so a save reads the stored settings first and puts the changes on those.
    @Test func changesAreSentOnTopOfWhatIsStoredNow() async throws {
        let (server, store) = try await loaded { $0.setConnector("jira", .notSet) }
        defer { store.stop(); server.stop() }
        var draft = store.settings
        draft.enabledSources = []
        #expect(await store.saveSettings(draft))
        draft = store.settings
        draft.enabledSources = [.slack]                                  // the owner turns Slack on
        var other = server.state.settings
        other.enabledSources = [.jira]                                   // meanwhile Jira was connected elsewhere
        server.state.setSettings(other)
        #expect(await store.saveSettings(draft))
        #expect(Set(server.state.settings.enabledSources) == [.jira, .slack])
    }

    @Test func aNoticeAboutARefusedLoginOpensItsCard() async throws {
        let (server, store) = try await loaded { $0.setConnector("slack", .refused) }
        defer { store.stop(); server.stop() }
        var shown = false
        store.onShowMainWindow = { shown = true }
        // The notice names the connector; its words are not read.
        store.openFromNotice(kind: .connectorRefused, sessionId: nil, connector: "github")
        #expect(store.route == .settings && store.focusedConnector == .github && shown)
        // One that names none still opens a card that needs the owner.
        store.route = .inbox; store.focusedConnector = nil
        store.openFromNotice(kind: .connectorRefused, sessionId: nil)
        #expect(store.route == .settings && store.focusedConnector == .slack)
    }

    @Test func anOlderCoreSavesByTheOldCalls() async throws {
        let (server, store) = try await loaded {
            $0.connectEnabled = false; $0.setConnector("jira", .notSet)
            var settings = $0.settings
            settings.scratchRoot = "~/mine"; settings.pollIntervalSeconds = 300
            $0.setSettings(settings)
        }
        defer { store.stop(); server.stop() }
        #expect(store.connector("jira")?.state == nil)
        let model = try form(store, .jira)
        #expect(model.form.submitTitle == "Save")
        await model.submit()
        #expect(model.finished && model.failure == nil)
        #expect(sent(server, "connectors.set_token") == 1)
        #expect(server.state.settings.jiraBaseUrl == "https://acme.atlassian.net")
        #expect(server.state.settings.jiraEmail == "sam@acme.example")
        #expect(server.state.settings.enabledSources.contains(.jira))
        #expect(server.state.settings.scratchRoot == "~/mine" && server.state.settings.pollIntervalSeconds == 300, "nothing else is reset")
        let card = ConnectorCard(.jira, try #require(store.connector("jira")))
        #expect(card.words == "Saved, not checked")
    }

    /// A Core up to 0.1.2 stores what it is sent as the whole of the settings.
    @Test func savingWithAnOlderCoreKeepsTheOtherSettings() async throws {
        let (server, store) = try await loaded {
            $0.connectEnabled = false
            var settings = $0.settings
            settings.scratchRoot = "~/mine"; settings.jiraEmail = "sam@acme.example"
            $0.setSettings(settings)
        }
        defer { store.stop(); server.stop() }
        var draft = store.settings
        draft.pollIntervalSeconds = 300
        #expect(await store.saveSettings(draft))
        #expect(server.state.settings.pollIntervalSeconds == 300)
        #expect(server.state.settings.scratchRoot == "~/mine" && server.state.settings.jiraEmail == "sam@acme.example")
    }

    @Test func disconnectingAsksOnceThenTurnsTheSourceOff() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let email = store.settings.jiraEmail
        let question = store.disconnectQuestion(.jira)
        #expect(question.title == "Disconnect Jira?")
        #expect(question.buttons.map(\.title) == ["Disconnect", "Cancel"])
        #expect(sent(server, "connectors.disconnect") == 0)
        await store.disconnectConnector(.jira)
        #expect(store.connector("jira")?.state == .notSet)
        #expect(!store.settings.enabledSources.contains(.jira))
        #expect(store.settings.jiraEmail == email)
    }

    @Test func checkingAgain() async throws {
        let (server, store) = try await loaded { $0.setConnector("slack", .unreachable) }
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.check": .milliseconds(200)]
        let running = Task { await store.checkConnector(.slack) }
        #expect(await waitUntil { store.checkingConnectors.contains("slack") })
        await running.value
        #expect(store.checkingConnectors.isEmpty)
        #expect(store.connector("slack")?.state == .connected)
    }

    /// A list asked before a change must not overwrite what came after it.
    @Test func aSlowOlderListDoesNotWin() async throws {
        let (server, store) = try await loaded { $0.setConnector("slack", .unreachable) }
        defer { store.stop(); server.stop() }
        server.state.silentConnectors = true
        let stale = try JSONValue(encoding: store.connectors)
        server.state.delayNextList(.milliseconds(400), answering: stale)
        let asked = { server.receivedMethods.count { $0 == "connectors.list" } }
        let before = asked()
        let slow = Task { await store.reloadConnectors() }
        // Not the last call: the rest of the first load may still be asking other things.
        #expect(await waitUntil { asked() > before })
        await store.checkConnector(.slack)
        await slow.value
        #expect(store.connector("slack")?.state == .connected)
    }

    @Test func theQueryIsTested() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await store.jqlTest.run("project = ABC")
        #expect(store.jqlTest.result == .count("Finds 23 tickets"))
        await store.jqlTest.run("nonsense ===")
        guard case .failed(let words) = store.jqlTest.result else { Issue.record("\(String(describing: store.jqlTest.result))"); return }
        #expect(!words.isEmpty)
    }

    @Test func anAnswerForAQueryThatWasEditedIsDropped() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        server.delays = ["connectors.test_query": .milliseconds(300)]
        let running = Task { await store.jqlTest.run("project = ABC") }
        #expect(await waitUntil { store.jqlTest.running })
        store.jqlTest.edited()
        await running.value
        #expect(store.jqlTest.result == nil && !store.jqlTest.running)
    }

    @Test func nothingToShowNamesTheToken() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        let secret = "bad-made-up-SECRET"
        server.override = { method, _ in method == "connectors.connect" ? .failure(RPCFailure(-32603, "could not save \(secret)")) : nil }
        let model = try form(store, .github, token: secret)
        await model.submit()
        guard case .other(let words) = model.failure else { Issue.record("\(String(describing: model.failure))"); return }
        #expect(!words.contains(secret))
        #expect(store.toast == nil)
        #expect(!"\(model.form)".contains(secret))
    }
}
