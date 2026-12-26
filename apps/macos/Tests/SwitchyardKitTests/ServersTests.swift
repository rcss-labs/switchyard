import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Servers", as an agent's panel reads and changes it, against the fake Core.
@MainActor @Suite(.serialized) struct ServersTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { $0.enableServers() }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        _ = await waitUntil { store.servers.supported }
        return (server, store)
    }

    /// The agent "s1" with its list read, as the panel on screen has it.
    private func shown(_ id: String = "s1", _ setUp: (FakeCoreState) -> Void = { $0.enableServers() }) async throws -> (FakeCoreServer, AppStore) {
        let (server, store) = try await loaded(setUp)
        store.servers.watch(id, true)
        await store.servers.load(id)
        return (server, store)
    }

    private func row(_ store: AppStore, _ name: String, of id: String = "s1") throws -> AgentServer {
        try #require(store.servers.of(id)?.servers.first { $0.name == name })
    }

    // MARK: The entry

    @Test func withoutTheCapabilityThereIsNoEntry() async throws {
        let (server, store) = try await loaded { _ in }
        defer { store.stop(); server.stop() }
        let session = try #require(store.session("s1"))
        #expect(!store.servers.supported && !store.offers(.servers, session))
        await store.servers.load("s1")
        #expect(!server.receivedMethods.contains { $0.hasPrefix("servers.") })
    }

    @Test func withTheCapabilityTheEntryFollowsEnvironment() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        #expect(store.offers(.servers, try #require(store.session("s1"))))
        let all = AgentPanel.allCases
        #expect(all.firstIndex(of: .servers) == all.firstIndex(of: .environment).map { $0 + 1 })
        #expect(AgentPanel.servers.title == "Servers" && !AgentPanel.servers.symbol.isEmpty)
    }

    // MARK: The list

    @Test func theListSaysNameProtocolDestinationAndState() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("s1"))
        #expect(view.servers.map(\.name) == ["db1", "build", "win-desk", "legacy"])
        #expect(view.servers.map(\.protocolWord) == ["SSH", "SSH", "RDP", "SSH"])
        #expect(view.servers.map(\.destination) == ["deploy@db1.example", "192.0.2.17, port 2222", "CORP\\pavel@win1.example", "root@legacy.example"])
        #expect(try row(store, "db1").stateWords.hasPrefix("Ready · "))
        #expect(try row(store, "db1").stateTone == .good && row(store, "db1").detail == nil)
        let build = try row(store, "build"), legacy = try row(store, "legacy")
        #expect(build.stateWords == "Needs you" && build.stateTone == .attention && build.detail == "Check the server's key.")
        #expect(legacy.stateWords == "Needs you" && legacy.detail == "The server refused the password.")
    }

    @Test func wordsOfANewerCoreAreShownAndCannotBeTriedOrOpened() throws {
        let json = #"""
        {"servers":[{"id":"a","name":"mgmt","protocol":"winrm","address":"fe80::1%en0","port":5986,"auth":"token","has_secret":false,
          "host_key":{"state":"none"},"state":"asleep","revision":1},
          {"id":"b","name":"x","protocol":"ssh","address":"::1","auth":"own","has_secret":false,"host_key":{"state":"none"},
          "state":"needs_you","problem":{"kind":"moon_phase","text":"Wait for a full moon."},"worked_at":"2026-12-26T14:02:00.5Z","revision":2}],
         "protocols":["ssh","rdp","winrm2"],"computer":"this computer","secret_store":"Keychain","usable":true}
        """#
        let view = try CoreJSON.decoder.decode(AgentServers.self, from: Data(json.utf8))
        let newer = view.servers[0]
        #expect(newer.protocolWord == "winrm" && newer.stateWords == "asleep")
        #expect(newer.destination == "fe80::1%en0, port 5986")
        let actions = newer.actions(in: view, finished: false)
        #expect(!actions.test && !actions.open && actions.edit && actions.remove)
        #expect(view.servers[1].stateWords == "Needs you" && view.servers[1].detail == "Wait for a full moon.")
        #expect(view.servers[1].actions(in: view, finished: false).test)
    }

    @Test func aServerThatAnswersWithoutATryOfThePasswordIsSaidQuietly() throws {
        let json = #"""
        {"id":"a","name":"win","protocol":"rdp","address":"w","auth":"password","has_secret":true,"host_key":{"state":"accepted"},
         "state":"new","problem":{"kind":"reached","text":"It answers. The password was not tried."},"worked_at":"2026-12-26T14:02:00Z"}
        """#
        let server = try CoreJSON.decoder.decode(AgentServer.self, from: Data(json.utf8))
        let at = try #require(server.workedAt)
        #expect(server.stateWords.hasPrefix("Answers · ") && server.stateWords != "Answers · " && at.timeIntervalSince1970 > 0)
        #expect(server.stateTone == nil && server.detail == "It answers. The password was not tried.")
        #expect(AgentServer(id: "c", name: "c", proto: "rdp", address: "c", auth: "own").stateWords == "Not tried yet")
        #expect(AgentServer(id: "b", name: "b", proto: "ssh", address: "b", auth: "own", state: "unreachable").stateWords == "Not reachable")
    }

    @Test func aFinishedAgentHasNoButtonsAndTheNoteSaysWhy() async throws {
        let (server, store) = try await shown("s6")
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("s6"))
        #expect(!view.usable && view.note == "This agent is finished. Its passwords are deleted.")
        #expect(!view.servers.isEmpty)
        let session = try #require(store.session("s6"))
        #expect(view.servers.allSatisfy { $0.actions(in: view, finished: session.state == .done) == ServerActions() })
    }

    @Test func anOldHostCanEditButNotTry() throws {
        var view = AgentServers(computer: "buildbox", usable: false, note: "Update Switchyard on buildbox to use servers.")
        view.servers = [AgentServer(id: "a", name: "db1", proto: "ssh", address: "db1.example", auth: "password")]
        let actions = view.servers[0].actions(in: view, finished: false)
        #expect(actions.edit && actions.remove && !actions.test && !actions.open)
    }

    @Test func openIsOnlyForRdpAndNeedsAProgram() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("s1"))
        #expect(view.servers.map { $0.actions(in: view, finished: false).open } == [false, false, true, false])
        #expect(view.servers.allSatisfy { $0.openBlocked(in: view) == nil })
        store.servers.watch("s2", true)
        await store.servers.load("s2")
        let other = try #require(store.servers.of("s2"))
        let desk = try #require(other.servers.first { $0.proto == "rdp" })
        #expect(other.rdpProgram == nil)
        #expect(desk.openBlocked(in: other) == "No RDP program was found. Install FreeRDP.")
    }

    // MARK: The keys

    @Test func anOfferedKeyIsAcceptedByTheFingerprintShown() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let build = try row(store, "build")
        let offered = try #require(build.keyToAccept)
        #expect(!build.keyChanged && offered.typeWord == "ED25519" && offered.fingerprint.hasPrefix("SHA256:"))
        store.servers.keyHold = .milliseconds(300)
        let hold = Task { await store.servers.holdKey(build.id, fingerprint: offered.fingerprint, of: "s1") }
        // Off for a moment after it first shows.
        try await Task.sleep(for: .milliseconds(50))
        #expect(!store.servers.isArmed(build.id, fingerprint: offered.fingerprint, in: "s1"))
        await store.servers.acceptShown(build, of: "s1")
        #expect(!server.receivedMethods.contains("servers.accept_key"))
        await hold.value
        #expect(store.servers.isArmed(build.id, fingerprint: offered.fingerprint, in: "s1"))
        #expect(!store.servers.isArmed(build.id, fingerprint: "SHA256:another", in: "s1"))
        await store.servers.acceptShown(build, of: "s1")
        #expect(server.state.servers.called("servers.accept_key").last?["fingerprint"]?.stringValue == offered.fingerprint)
        #expect(try row(store, "build").keyToAccept == nil)
    }

    @Test func aChangedKeyShowsTheOldAndTheNewOne() async throws {
        let (server, store) = try await shown("s3")
        defer { store.stop(); server.stop() }
        let changed = try row(store, "db2", of: "s3")
        #expect(changed.keyChanged)
        #expect(changed.hostKey.accepted?.fingerprint != nil)
        #expect(changed.keyToAccept?.fingerprint != changed.hostKey.accepted?.fingerprint)
        #expect(changed.stateWords == "Key changed" && changed.stateTone == .bad)
        #expect(changed.detail == "The server's key has changed. Nothing is sent to it until you accept the new key.")
    }

    @Test func aChangedKeyIsAcceptedOnlyAfterAQuestionWithBothFingerprints() async throws {
        let (server, store) = try await shown("s3")
        defer { store.stop(); server.stop() }
        let changed = try row(store, "db2", of: "s3")
        let old = try #require(changed.hostKey.accepted).fingerprint, new = try #require(changed.keyToAccept).fingerprint
        store.servers.keyHold = .zero
        await store.servers.holdKey(changed.id, fingerprint: new, of: "s3")
        await store.servers.acceptShown(changed, of: "s3")
        let question = try #require(store.servers.question?.question)
        // Broken by the app into lines that fit the sheet: else it breaks them itself, with a hyphen in the fingerprint.
        let lines = question.message.split(separator: "\n").map(String.init)
        #expect(lines.filter { !$0.contains(" ") }.allSatisfy { $0.count <= 24 })
        let whole = lines.joined()
        #expect(question.title == "Accept the new key?" && whole.contains(old) && whole.contains(new))
        #expect(lines.first == "db2 no longer shows what you accepted. That is so after it was set up anew, and also when another machine answers in its place.")
        #expect(lines.contains("Accepted before · ED25519") && lines.contains("Shown now · ED25519"))
        // Return presses nothing that accepts.
        #expect(question.buttons.map(\.role) == [.cancel, .destructive] && question.buttons.map(\.title) == ["Cancel", "Accept the new key"])
        question.resolve(.button(0))
        store.servers.questionEnded()
        #expect(!server.receivedMethods.contains("servers.accept_key"))
        await store.servers.acceptShown(changed, of: "s3")
        store.servers.question?.question.resolve(.button(1))
        #expect(await waitUntil { server.state.servers.called("servers.accept_key").last?["fingerprint"]?.stringValue == new })
    }

    @Test func aKeyThatIsAnotherByNowIsSaidAndTheListReadAgain() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let build = try row(store, "build")
        server.state.servers.change("s1") { $0[1].hostKey.offered = ServerKeyPrint(keyType: "ssh-ed25519", fingerprint: "SHA256:another") }
        store.servers.keyHold = .zero
        await store.servers.holdKey(build.id, fingerprint: build.keyToAccept!.fingerprint, of: "s1")
        // What was on screen is sent, not what has arrived since.
        await store.servers.load("s1")
        await store.servers.acceptShown(build, of: "s1")
        #expect(server.state.servers.called("servers.accept_key").last?["fingerprint"]?.stringValue == build.keyToAccept!.fingerprint)
        #expect(store.servers.problem(of: build.id, in: "s1") == "The server shows another key now.")
        #expect(try row(store, "build").keyToAccept?.fingerprint == "SHA256:another")
    }

    @Test func aCertificateIsNamedAsOne() {
        #expect(ServerKeyPrint(keyType: "x509", fingerprint: "AA").typeWord == "Certificate")
        #expect(ServerKeyPrint(keyType: "ecdsa-sha2-nistp256", fingerprint: "a").typeWord == "ECDSA")
        #expect(ServerKeyPrint(keyType: "ssh-rsa", fingerprint: "a").typeWord == "RSA")
        #expect(ServerKeyPrint(keyType: "sk-new", fingerprint: "a").typeWord == "sk-new")
    }

    // MARK: The form

    @Test func theFormSendsTheFieldsOfServerInput() {
        var draft = ServerDraft()
        draft.name = " db1 "; draft.address = " db1.example "
        #expect(draft.input == ServerInput(name: "db1", proto: "ssh", address: "db1.example", auth: "password"))
        #expect(draft.input.params == ["name": "db1", "protocol": "ssh", "address": "db1.example", "auth": "password"])
        draft.port = "2222"; draft.user = "deploy"; draft.auth = "key_file"; draft.keyFile = "~/.ssh/id_deploy"
        #expect(draft.input.params == ["name": "db1", "protocol": "ssh", "address": "db1.example", "port": 2222, "user": "deploy",
                                       "auth": "key_file", "key_file": "~/.ssh/id_deploy"])
        // A path typed for another way of signing in is not sent.
        draft.auth = "own"
        #expect(draft.input.keyFile == nil)
    }

    @Test func aPortThatIsNoneStopsTheSave() {
        var draft = ServerDraft()
        draft.name = "a"; draft.address = "b"
        #expect(draft.complete)
        for wrong in ["0", "65536", "ssh", "-1", "22 33"] {
            draft.port = wrong
            #expect(draft.portProblem == "A port is a number from 1 to 65535." && !draft.complete, "\(wrong)")
        }
        draft.port = " 22 "
        #expect(draft.portProblem == nil && draft.input.port == 22)
    }

    @Test func theSecretIsSentOnlyWhenTypedAndWhereOneIsTaken() {
        var draft = ServerDraft()
        #expect(draft.secretToSend == nil)
        draft.secret = " pa ss "
        #expect(draft.secretToSend == " pa ss ")
        draft.auth = "own"
        #expect(draft.secretToSend == nil)
        // A password typed here does not become a key's passphrase.
        draft.auth = "key_file"
        #expect(draft.secretToSend == nil)
    }

    @Test func aForgottenPasswordCanBeKeptAfterAll() {
        var draft = ServerDraft(AgentServer(id: "a", name: "db1", proto: "ssh", address: "db1.example", auth: "password", hasSecret: true))
        draft.forgetSecret()
        draft.keepSecret()
        #expect(draft.showsSaved && !draft.forgets)
        // And a replacement that was not typed after all.
        draft.replaceSecret()
        #expect(draft.isReplacing)
        draft.secret = "half"
        draft.keepSecret()
        #expect(draft.showsSaved && !draft.isReplacing && draft.secret.isEmpty)
    }

    @Test func onlyProtocolsThatCoreAndTheAppKnowAreOffered() async throws {
        #expect(AgentServers(protocols: ["winrm", "rdp", "ssh"]).offeredProtocols == ["rdp", "ssh"])
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.override = { method, _ in
            method == "servers.list" ? .success(["servers": [], "protocols": ["winrm", "rdp"], "computer": "this computer", "secret_store": "Keychain", "usable": true]) : nil
        }
        await store.servers.load("s1")
        store.servers.add(to: "s1")
        #expect(store.servers.editor?.draft.proto == "rdp")
    }

    @Test func aLateAnswerDoesNotTouchTheFormThatIsOpenNow() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.delays["servers.save"] = .milliseconds(300)
        for refused in [true, false] {
            store.servers.add(to: "s1")
            let old = try #require(store.servers.editor)
            old.draft.name = refused ? "db1" : "late"; old.draft.address = "a.example"; old.draft.secret = "old"
            let save = Task { await store.servers.save(old) }
            #expect(await waitUntil { old.saving })
            store.servers.add(to: "s3")
            let new = try #require(store.servers.editor)
            new.draft.secret = "new"
            await save.value
            #expect(store.servers.editor === new && new.draft.secret == "new" && new.refusal == nil && !new.saving)
            #expect(old.draft.secret.isEmpty)
        }
    }

    @Test func anotherAgentOrPanelClosesTheFormAndForgetsThePassword() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.open(agent: "s1", panel: .servers)
        for leave in [{ store.open(agent: "s3", panel: .servers) }, { store.closePanel() }, { store.route = .inbox }] {
            store.open(agent: "s1", panel: .servers)
            store.servers.add(to: "s1")
            let editor = try #require(store.servers.editor)
            editor.draft.secret = "typed"
            leave()
            #expect(store.servers.editor == nil && editor.draft.secret.isEmpty)
        }
    }

    @Test func theCommandsOfTheDesign() throws {
        #expect(AgentServers.installFreeRDP == "brew install freerdp")
        // The command that updates a host is Core's: the app builds none.
        let json = #"""
        {"servers":[],"protocols":["ssh"],"computer":"buildbox","secret_store":"Keychain","usable":false,
         "note":"Update Switchyard on buildbox to use servers.","update_command":"yard host add buildbox 'ci@b; x'"}
        """#
        #expect(try CoreJSON.decoder.decode(AgentServers.self, from: Data(json.utf8)).updateCommand == "yard host add buildbox 'ci@b; x'")
        #expect(AgentServers(usable: false, note: "buildbox is not connected.").updateCommand == nil)
    }

    @Test func eachWayOfSigningInHasItsFields() {
        var draft = ServerDraft()
        #expect(draft.authChoices.map(\.label) == ["Password", "Key file", "My own SSH setup"])
        #expect(draft.showsSecretField && !draft.showsKeyFile)
        draft.auth = "key_file"
        #expect(draft.showsKeyFile && draft.showsSecretField && draft.secretLabel == "Passphrase")
        draft.auth = "own"
        #expect(!draft.showsKeyFile && !draft.showsSecretField)
        #expect(draft.portHint == "Empty: 22, or what your SSH configuration says.")
        draft.auth = "key_file"
        draft.setProtocol("rdp")
        #expect(draft.auth == "password" && draft.portHint == "Empty: 3389")
        #expect(draft.authChoices.map(\.label) == ["Password", "The RDP program asks"])
    }

    @Test func aSavedPasswordIsOnlySaidToBeSaved() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        var draft = ServerDraft(try row(store, "db1"))
        #expect(draft.secret.isEmpty && draft.showsSaved && !draft.showsSecretField)
        draft.replaceSecret()
        #expect(!draft.showsSaved && draft.showsSecretField)
        draft = ServerDraft(try row(store, "db1"))
        draft.forgetSecret()
        #expect(draft.forgets && !draft.showsSaved)
        // Another way of signing in: what was saved goes by itself, and nothing says "Saved".
        draft = ServerDraft(try row(store, "db1"))
        draft.auth = "key_file"
        #expect(!draft.showsSaved && draft.showsSecretField)
    }

    @Test func forgettingSendsOnlyThatItIsForgotten() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.servers.edit(try row(store, "db1"), of: "s1")
        let editor = try #require(store.servers.editor)
        editor.draft.forgetSecret()
        await store.servers.save(editor)
        let sent = try #require(server.state.servers.called("servers.save").last)
        #expect(sent["forget_secret"] == .bool(true) && sent["secret"] == nil)
        #expect(try !row(store, "db1").hasSecret)
    }

    @Test func saveAndTrySavesThenTriesAndKeepsNoPassword() async throws {
        let defaults = RecordingViewState()
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.enableServers()
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: defaults)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.servers.supported })
        store.open(agent: "s1", panel: .servers)
        await store.servers.load("s1")
        store.servers.add(to: "s1")
        let editor = try #require(store.servers.editor)
        editor.draft.name = "new1"; editor.draft.address = "192.0.2.40"; editor.draft.secret = "s3cret-Value"
        await store.servers.save(editor)
        #expect(store.servers.editor == nil && editor.draft.secret.isEmpty)
        let calls = server.receivedMethods.filter { $0 == "servers.save" || $0 == "servers.try" }
        #expect(calls == ["servers.save", "servers.try"])
        let sent = try #require(server.state.servers.called("servers.save").last)
        #expect(sent["secret"]?.stringValue == "s3cret-Value")
        #expect(sent["session_id"]?.stringValue == "s1")
        #expect(sent["server"] == ["name": "new1", "protocol": "ssh", "address": "192.0.2.40", "auth": "password"])
        let added = try row(store, "new1")
        #expect(server.state.servers.called("servers.try").last?["id"]?.stringValue == added.id)
        #expect(added.hasSecret && added.keyToAccept != nil)
        // In nothing the app keeps or shows.
        var all = ""
        dump(store.servers, to: &all)
        dump(store.toast, to: &all)
        all += String(decoding: try JSONEncoder().encode(defaults.load() ?? ViewState()), as: UTF8.self)
        #expect(!all.contains("s3cret-Value"))
    }

    @Test func closingTheFormForgetsWhatWasTyped() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.servers.add(to: "s1")
        let editor = try #require(store.servers.editor)
        editor.draft.secret = "typed"
        store.servers.closeEditor()
        #expect(store.servers.editor == nil && editor.draft.secret.isEmpty)
    }

    @Test func aRefusalIsShownBesideItsFieldAndNothingCloses() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        store.servers.add(to: "s1")
        let editor = try #require(store.servers.editor)
        editor.draft.name = "DB1"; editor.draft.address = "a.example"; editor.draft.secret = "x"
        await store.servers.save(editor)
        #expect(store.servers.editor === editor && editor.draft.secret == "x")
        #expect(editor.refusal == "This agent already has a server named db1." && editor.refusedField == .name)
        editor.draft.name = "other"; editor.draft.address = "u@a.example"
        await store.servers.save(editor)
        #expect(editor.refusedField == .address && editor.refusal == "Put the user name and the port into their own fields.")
        #expect(!server.receivedMethods.contains("servers.try"))
    }

    @Test func theFieldIsTheOneCoreNamesInTheRefusal() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let cases: [(String, ServerField?)] = [("name", .name), ("protocol", .protocolField), ("address", .address), ("port", .port),
                                               ("user", .user), ("auth", .auth), ("key_file", .keyFile), ("secret", .secret), ("jump_host", nil)]
        store.servers.add(to: "s1")
        let editor = try #require(store.servers.editor)
        editor.draft.name = "a"; editor.draft.address = "b"
        for (field, expected) in cases {
            server.override = { method, _ in method == "servers.save" ? .failure(RPCFailure(-32602, "Not taken.", data: ["field": .string(field)])) : nil }
            await store.servers.save(editor)
            #expect(editor.refusedField == expected && editor.refusal == "Not taken.", "\(field)")
        }
        // No field: the words are not searched.
        server.override = { method, _ in method == "servers.save" ? .failure(RPCFailure(-32005, "This name, port and password are too much.")) : nil }
        await store.servers.save(editor)
        #expect(editor.refusedField == nil && editor.refusal == "This name, port and password are too much.")
    }

    // MARK: Try, open, remove

    @Test func whileATryRunsTheRowSaysSoAndItsButtonsWait() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.delays["servers.try"] = .milliseconds(400)
        let id = try row(store, "legacy").id
        let task = Task { await store.servers.tryServer(id, of: "s1") }
        #expect(await waitUntil { store.servers.isTrying(id, in: "s1") })
        #expect(!store.servers.isTrying(try row(store, "db1").id, in: "s1"))
        await store.servers.tryServer(id, of: "s1")
        await task.value
        #expect(!store.servers.isTrying(id, in: "s1"))
        #expect(server.receivedMethods.filter { $0 == "servers.try" }.count == 1)
    }

    @Test func aRefusedTryIsSaidOnTheRow() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.state.servers.stop("s1")
        let id = try row(store, "db1").id
        await store.servers.tryServer(id, of: "s1")
        #expect(store.servers.problem(of: id, in: "s1") == "Start the agent to try the connection.")
    }

    @Test func openRunsWhatCoreAnswersAndShowsItsLine() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let ran = Ran()
        store.servers.runProgram = { await ran.take($0, answer: "win-desk: the certificate is not the accepted one.") }
        store.servers.openHold = .zero
        let id = try row(store, "win-desk").id
        await store.servers.open(id, of: "s1")
        #expect(await waitUntil { store.servers.problem(of: id, in: "s1") != nil })
        #expect(await ran.all == [["/usr/local/bin/yard", "servers", "open", "--session", "s1", id]])
        #expect(store.servers.problem(of: id, in: "s1") == "win-desk: the certificate is not the accepted one.")
        store.servers.runProgram = { await ran.take($0, answer: nil) }
        await store.servers.open(id, of: "s1")
        #expect(store.servers.problem(of: id, in: "s1") == nil)
    }

    @Test func openStaysHeldAMomentAfterTheProgramStarted() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let ran = Ran()
        // A desktop that stays open.
        store.servers.runProgram = { argv in _ = await ran.take(argv, answer: nil); try? await Task.sleep(for: .seconds(20)); return nil }
        #expect(store.servers.openHold == .seconds(3))
        store.servers.openHold = .milliseconds(300)
        let id = try row(store, "win-desk").id
        let task = Task { await store.servers.open(id, of: "s1") }
        #expect(await waitUntil { store.servers.isOpening(id, in: "s1") })
        await store.servers.open(id, of: "s1")
        await store.servers.tryServer(id, of: "s1")
        await task.value
        #expect(!store.servers.isBusy(id, in: "s1") && !store.servers.isOpening(id, in: "s1"))
        #expect(await ran.all.count == 1 && !server.receivedMethods.contains("servers.try"))
    }

    @Test func aRowThatIsBusyIsNotRemovedAndARemovalHoldsIt() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.delays["servers.try"] = .milliseconds(300)
        let id = try row(store, "db1").id
        let trying = Task { await store.servers.tryServer(id, of: "s1") }
        #expect(await waitUntil { store.servers.isBusy(id, in: "s1") })
        await store.servers.remove(id, of: "s1")
        #expect(!server.receivedMethods.contains("servers.remove"))
        await trying.value
        server.delays["servers.remove"] = .milliseconds(300)
        let removing = Task { await store.servers.remove(id, of: "s1") }
        #expect(await waitUntil { store.servers.isBusy(id, in: "s1") })
        await store.servers.tryServer(id, of: "s1")
        await removing.value
        #expect(server.receivedMethods.filter { $0 == "servers.try" }.count == 1)
    }

    @Test func anAnswerThatWasOvertakenIsReadAgainInsteadOfShown() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.delays["servers.try"] = .milliseconds(300)
        server.override = { method, _ in
            method == "servers.try" ? .success(["servers": [], "protocols": ["ssh"], "computer": "this computer", "secret_store": "Keychain", "usable": true]) : nil
        }
        let id = try row(store, "db1").id
        let trying = Task { await store.servers.tryServer(id, of: "s1") }
        #expect(await waitUntil { server.receivedMethods.contains("servers.try") })
        await store.servers.load("s1")
        let lists = server.receivedMethods.filter { $0 == "servers.list" }.count
        await trying.value
        #expect(store.servers.of("s1")?.servers.count == 4)
        #expect(server.receivedMethods.filter { $0 == "servers.list" }.count == lists + 1)
    }

    @Test func thePasswordIsInNoDumpOrDebugText() {
        var draft = ServerDraft()
        draft.name = "db1"; draft.secret = "hunter2-invented"
        var dumped = ""
        dump(draft, to: &dumped)
        for text in [dumped, "\(draft)", String(reflecting: draft), String(describing: Optional(draft))] {
            #expect(!text.contains("hunter2") && text.contains("db1"))
        }
    }

    @Test func anOldNoteGoesWhenTheServerChanges() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        server.state.servers.stop("s1")
        let id = try row(store, "db1").id
        await store.servers.tryServer(id, of: "s1")
        await store.servers.load("s1")
        #expect(store.servers.problem(of: id, in: "s1") != nil)
        server.state.servers.change("s1") { $0[0].state = "unreachable" }
        await store.servers.load("s1")
        #expect(store.servers.problem(of: id, in: "s1") == nil)
    }

    @Test func aProgramThatFailsGivesItsLastLine() async {
        #expect(await ServerOpener.run(["/bin/sh", "-c", "exit 0"]) == nil)
        #expect(await ServerOpener.run(["/bin/sh", "-c", "echo first >&2; echo no certificate >&2; echo >&2; exit 2"]) == "no certificate")
        #expect(await ServerOpener.run(["/bin/sh", "-c", "exit 3"]) == "The RDP program ended with code 3.")
        // More than a pipe holds.
        #expect(await ServerOpener.run(["/bin/sh", "-c", "i=0; while [ $i -lt 5000 ]; do echo 0123456789012345678901234567890 >&2; i=$((i+1)); done; echo end >&2; exit 1"]) == "end")
        #expect(await ServerOpener.run(["yard"]) != nil)
        #expect(await ServerOpener.run(["/nowhere/yard"]) != nil)
        #expect(await ServerOpener.run([]) != nil)
        // Its stderr is no pipe: the desktop must not end when this app does.
        #expect(await ServerOpener.run(["/bin/sh", "-c", "if test -p /dev/fd/2; then exit 9; fi"]) == nil)
    }

    @Test func removingAsksOnce() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let db1 = try row(store, "db1")
        store.servers.askToRemove(db1, of: "s1")
        let question = try #require(store.servers.question?.question)
        #expect(question.title == "Remove db1?" && question.message == "Its password is deleted.")
        #expect(question.buttons.map(\.title) == ["Remove", "Cancel"])
        question.resolve(.button(1))
        store.servers.questionEnded()
        #expect(store.servers.question == nil && !server.receivedMethods.contains("servers.remove"))
        store.servers.askToRemove(db1, of: "s1")
        store.servers.question?.question.resolve(.button(0))
        #expect(await waitUntil { store.servers.of("s1")?.servers.contains { $0.name == "db1" } == false })
        #expect(server.state.servers.called("servers.remove").last?["id"]?.stringValue == db1.id)
    }

    // MARK: Events

    @Test func aChangeOfThisAgentIsReadAgainAndOfAnotherNot() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        func lists() -> Int { server.receivedMethods.filter { $0 == "servers.list" }.count }
        let before = lists()
        server.broadcast(.serversChanged(sessionId: "s3"))
        try await Task.sleep(for: .milliseconds(200))
        #expect(lists() == before)
        server.state.servers.change("s1") { $0[0].name = "db9" }
        server.broadcast(.serversChanged(sessionId: "s1"))
        #expect(await waitUntil { store.servers.of("s1")?.servers.first?.name == "db9" })
        #expect(try CoreJSON.decoder.decode(Event.self, from: Data(#"{"type":"servers_changed","data":{"session_id":"s1"}}"#.utf8)) == .serversChanged(sessionId: "s1"))
    }

    @Test func theNoticeOfAServerOpensItsPanel() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        #expect(try CoreJSON.decoder.decode(NoticeKind.self, from: Data(#""server_needs_you""#.utf8)) == .serverNeedsYou)
        store.openFromNotice(kind: .serverNeedsYou, sessionId: "s1")
        #expect(store.onScreenAgent == "s1" && store.panel == .servers)
    }

    // MARK: Room

    @Test func longNamesAndManyServersAreKeptWhole() async throws {
        let (server, store) = try await shown()
        defer { store.stop(); server.stop() }
        let name = String(repeating: "n", count: 40)
        server.state.servers.change("s1") { list in
            list = (0..<20).map { AgentServer(id: "m\($0)", name: $0 == 0 ? name : "s\($0)", proto: "ssh", address: "2001:db8:85a3::8a2e:370:7334", port: 22, auth: "own") }
        }
        await store.servers.load("s1")
        let view = try #require(store.servers.of("s1"))
        #expect(view.servers.count == 20 && view.servers[0].name == name)
        #expect(view.servers[0].destination == "2001:db8:85a3::8a2e:370:7334, port 22")
    }
}

// MARK: Databases

extension ServersTests {
    /// The agent "pg1" of the stand-in, which has a database of each kind.
    private func databases() async throws -> (FakeCoreServer, AppStore) { try await shown("pg1") }

    private func form(_ store: AppStore, editing name: String? = nil) throws -> DatabaseEditor {
        if let name { store.servers.edit(try row(store, name, of: "pg1"), of: "pg1") } else { store.servers.addDatabase(to: "pg1") }
        return try #require(store.servers.databaseEditor)
    }

    private func typed(_ draft: inout DatabaseDraft) {
        draft.name = " stock "; draft.address = "stock.internal"; draft.database = "shop"; draft.user = "agent_ro"; draft.secret = "invented"
    }

    /// Saves the open form and gives what `servers.save` got.
    private func sent(_ server: FakeCoreServer, _ store: AppStore, _ editor: DatabaseEditor) async throws -> JSONValue {
        await store.servers.save(editor)
        #expect(editor.refusal == nil)
        return try #require(server.state.servers.called("servers.save").last)
    }

    @Test func aDatabaseRowShowsReadsOnly() throws {
        // The answer all three apps draw.
        let fixture = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../crates/proto/tests/fixtures/databases.json").standardized
        let view = try CoreJSON.decoder.decode(AgentServers.self, from: Data(contentsOf: fixture))
        let orders = view.servers[1], billing = view.servers[3]
        #expect(orders.protocolWord == "Postgres" && view.servers[2].protocolWord == "MongoDB")
        #expect(orders.destination == "agent_ro@orders.internal / shop")
        #expect(view.servers[2].destination == "reader@10.0.4.9, port 27018 / events")
        #expect(billing.destination == "agent_ro@billing.cluster.eu-west-1.rds.amazonaws.com")
        #expect(orders.stateWords.hasPrefix("Reads only · ") && orders.stateTone == .good && orders.detail == nil)
        #expect(orders.route(in: view) == "through db1 · 30 s, 500 rows")
        #expect(billing.route(in: view) == "600 s, 10000 rows")
        #expect(view.servers[0].route(in: view) == nil)
        #expect(orders.actions(in: view, finished: false) == ServerActions(edit: true, remove: true, test: true))
        #expect(orders.tls?.ca?.words == "global-bundle.pem · 108 certificates")
        #expect(view.offeredDatabaseProtocols == ["postgres", "mongodb"] && view.databaseHowto?["postgres"]?.contains("pg_read_all_data") == true)
    }

    @Test func aLoginThatCanWriteShowsItsFindings() async throws {
        let (server, store) = try await databases()
        defer { store.stop(); server.stop() }
        var events = try row(store, "events", of: "pg1")
        #expect(events.stateWords == "Needs you" && events.stateTone == .attention)
        #expect(events.detail == "This login can write: It may insert and remove in \"events\". Use a login that can only read.")
        // Notes of a login that only reads are no warning.
        events.state = "ready"; events.problem = nil; events.workedAt = Date()
        events.access = ServerAccess(readsOnly: true, findings: ["It may call a function of its owner."])
        #expect(events.detail == nil && events.stateTone == .good)
    }

    @Test func theFormSendsWhatTheContractNames() async throws {
        let (server, store) = try await databases()
        defer { store.stop(); server.stop() }
        var editor = try form(store)
        #expect(editor.draft.kind == "postgres" && editor.draft.portHint == "5432")
        #expect(editor.draft.seconds == "30" && editor.draft.rows == "500")
        typed(&editor.draft)
        editor.draft.hide = "email, phone,, *name* "
        var params = try await sent(server, store, editor)
        #expect(params["server"] == .object([
            "name": "stock", "protocol": "postgres", "address": "stock.internal", "user": "agent_ro", "auth": "password",
            "database": "shop", "tls": ["mode": "public"], "limits": ["seconds": 30, "rows": 500], "hide": ["email", "phone", "*name*"],
        ]))
        #expect(params["secret"]?.stringValue == "invented")

        // A CA file, through a server, with a port and limits of the owner's.
        editor = try form(store)
        typed(&editor.draft)
        editor.draft.name = "with-ca"; editor.draft.port = "6432"; editor.draft.through = "sv-jump"; editor.draft.certificate = "ca"
        editor.draft.seconds = "60"; editor.draft.rows = "1000"
        editor.draft.chooseCa(name: "root.pem", data: Data("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n".utf8))
        params = try await sent(server, store, editor)
        #expect(params["server"]?["tls"] == ["mode": "ca", "ca": "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"])
        #expect(params["server"]?["ca_name"] == "root.pem" && params["server"]?["through"] == "sv-jump")
        #expect(params["server"]?["port"] == 6432 && params["server"]?["limits"] == ["seconds": 60, "rows": 1000])

        for way in ["pinned", "none"] {
            editor = try form(store)
            typed(&editor.draft)
            editor.draft.name = way; editor.draft.through = "sv-jump"; editor.draft.certificate = way
            params = try await sent(server, store, editor)
            #expect(params["server"]?["tls"] == ["mode": .string(way)])
        }

        // An AWS login: a profile and a region, and no password.
        editor = try form(store)
        typed(&editor.draft)
        editor.draft.name = "rds"
        editor.draft.auth = "aws_sso"
        editor.draft.secret = "typed for nothing"
        editor.draft.profile = " admin "; editor.draft.region = "eu-west-1"
        params = try await sent(server, store, editor)
        #expect(params["server"]?["auth"] == "aws_sso" && params["server"]?["aws"] == ["profile": "admin", "region": "eu-west-1"])
        #expect(params["secret"] == nil && params["forget_secret"] == nil)

        // A saved one opens as it is and is sent back whole.
        editor = try form(store, editing: "orders")
        #expect(editor.draft.showsSaved && editor.draft.certificate == "ca")
        params = try await sent(server, store, editor)
        #expect(params["server"] == .object([
            "id": "sv-orders", "name": "orders", "protocol": "postgres", "address": "orders.internal", "user": "agent_ro", "auth": "password",
            "database": "shop", "tls": ["mode": "ca"], "through": "sv-jump", "limits": ["seconds": 30, "rows": 500], "hide": ["email", "phone", "*name*"],
        ]))
        #expect(params["secret"] == nil && params["forget_secret"] == nil)
        // It was tried after saving.
        #expect(server.state.servers.called("servers.try").last?["id"] == "sv-orders")

        editor = try form(store, editing: "billing")
        params = try await sent(server, store, editor)
        #expect(params["server"] == .object([
            "id": "sv-billing", "name": "billing", "protocol": "postgres", "address": "billing.cluster.eu-west-1.rds.amazonaws.com",
            "user": "agent_ro", "auth": "aws_sso", "tls": ["mode": "public"], "aws": ["profile": "admin", "region": "eu-west-1"],
            "limits": ["seconds": 600, "rows": 10000],
        ]))
        #expect(params["secret"] == nil && params["forget_secret"] == nil)
    }

    @Test func noneIsOfferedOnlyThroughAServer() async throws {
        #expect(DatabaseDraft.certificateWays(through: "").map(\.id) == ["public", "ca", "pinned"])
        let ways = DatabaseDraft.certificateWays(through: "sv-jump")
        #expect(ways.map(\.label) == ["Public authority", "A CA file", "This certificate only", "None (only through a server)"])
        #expect(ways.map(\.id) == ["public", "ca", "pinned", "none"])
        // An AWS login's token needs a certificate.
        #expect(!DatabaseDraft.certificateWays(through: "sv-jump", signIn: "aws_sso").contains { $0.id == "none" })
        var draft = DatabaseDraft()
        draft.through = "sv-jump"; draft.certificate = "none"
        draft.through = ""
        #expect(draft.certificate == "public")
        draft.through = "sv-jump"; draft.certificate = "none"; draft.auth = "aws_sso"
        #expect(draft.certificate == "public")

        // Only an SSH server of this agent is a way there.
        let (server, store) = try await databases()
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("pg1"))
        #expect(DatabaseDraft().throughChoices(in: view.servers).map(\.label) == ["Directly", "through db1"])
        #expect(DatabaseDraft().throughChoices(in: view.servers).map(\.id) == ["", "sv-jump"])
    }

    @Test func awsLoginIsPostgresOnly() throws {
        #expect(DatabaseDraft.signInWays(kind: "postgres").map(\.label) == ["Password", "AWS login (SSO profile)"])
        #expect(DatabaseDraft.signInWays(kind: "mongodb").map(\.id) == ["password"])
        var draft = DatabaseDraft()
        draft.auth = "aws_sso"; draft.profile = "admin"; draft.region = "eu-west-1"
        #expect(!draft.showsSecretField)
        draft.kind = "mongodb"
        #expect(draft.auth == "password" && draft.showsSecretField && draft.portHint == "27017")
        #expect(draft.input().aws == nil)
    }

    /// Core deletes the password with the protocol.
    @Test func aSavedPasswordIsOfOneKindOfDatabase() {
        var draft = DatabaseDraft(AgentServer(id: "a", name: "orders", proto: "postgres", address: "a", auth: "password", hasSecret: true))
        draft.replaceSecret()
        draft.kind = "mongodb"
        #expect(!draft.showsSaved && draft.showsSecretField && !draft.isReplacing)
        draft.kind = "postgres"
        draft.keepSecret()
        draft.kind = "mongodb"
        #expect(!draft.showsSaved && draft.showsSecretField)
        draft.kind = "postgres"
        #expect(draft.showsSaved)
    }

    @Test func aFieldRefusalStandsBesideItsField() async throws {
        let (server, store) = try await databases()
        defer { store.stop(); server.stop() }
        let cases: [(ServerField, String)] = [(.database, "Name the database."), (.tls, "Choose how the certificate is checked."),
                                             (.through, "Choose an SSH server of this agent."), (.aws, "An AWS login needs a profile and a region."),
                                             (.limits, "The limits are 1 to 600 seconds and 1 to 10000 rows."), (.hide, "Hide at most 50 column names.")]
        for (field, words) in cases {
            server.state.servers.refuse(field.rawValue, words)
            let editor = try form(store)
            typed(&editor.draft)
            await store.servers.save(editor)
            #expect(editor.refusedField == field && editor.refusal == words && !editor.saving)
            #expect(store.servers.databaseEditor === editor && editor.draft.secret == "invented")
            store.servers.closeEditor()
            #expect(store.servers.databaseEditor == nil && editor.draft.secret.isEmpty)
        }
    }

    @Test func withoutTheCapabilityNothingIsOffered() async throws {
        let (server, store) = try await shown("pg1") { state in
            state.enableServers()
            state.servers.withoutDatabases()
        }
        defer { store.stop(); server.stop() }
        let view = try #require(store.servers.of("pg1"))
        #expect(view.offeredDatabaseProtocols.isEmpty)
        #expect(AgentServers.reach(view) == "This agent reaches them by name: yard connect NAME")
        store.servers.addDatabase(to: "pg1")
        #expect(store.servers.databaseEditor == nil)
        // A database that comes anyway is a server of a protocol the app does not know.
        let orders = try row(store, "orders", of: "pg1")
        #expect(orders.actions(in: view, finished: false) == ServerActions(edit: true, remove: true))
        store.servers.edit(orders, of: "pg1")
        #expect(store.servers.databaseEditor == nil && store.servers.editor != nil)
    }

    @Test func theCaTextIsSentAndNeverShown() async throws {
        let (server, store) = try await databases()
        defer { store.stop(); server.stop() }
        #expect(AgentServers.reach(store.servers.of("pg1")).hasSuffix(", or yard query NAME for a database"))
        let pem = "-----BEGIN CERTIFICATE-----\nU0VDUkVU\n-----END CERTIFICATE-----\n"
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("switchyard-ca-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("two.pem"), big = folder.appendingPathComponent("big.pem")
        try Data((pem + pem).utf8).write(to: file)
        try Data(count: 512 * 1024 + 1).write(to: big)

        let editor = try form(store)
        typed(&editor.draft)
        editor.draft.certificate = "ca"
        #expect(editor.draft.caWords == nil)
        editor.draft.chooseCa(at: big)
        #expect(editor.draft.caProblem == "This file is too big for a CA file." && editor.draft.caWords == nil)
        #expect(editor.draft.input().tls?.ca == nil)
        // Nothing is saved while the file the owner chose is not in it.
        #expect(!editor.draft.complete)
        // An empty one would leave the old authority in place without a word.
        editor.draft.chooseCa(name: "empty.pem", data: Data())
        #expect(editor.draft.caProblem == "This file is empty." && !editor.draft.complete)
        editor.draft.certificate = "public"
        #expect(editor.draft.complete)
        editor.draft.certificate = "ca"
        editor.draft.chooseCa(at: folder.appendingPathComponent("missing.pem"))
        #expect(editor.draft.caProblem != nil && !editor.draft.complete)
        editor.draft.chooseCa(at: file)
        #expect(editor.draft.caProblem == nil && editor.draft.caWords == "two.pem" && editor.draft.complete)
        #expect(!String(describing: editor.draft).contains("U0VDUkVU") && !String(reflecting: editor.draft.input()).contains("U0VDUkVU"))
        var text = ""
        dump(editor.draft, to: &text); dump(editor.draft.input(), to: &text)
        #expect(!text.contains("U0VDUkVU") && !text.contains("invented"))

        let params = try await sent(server, store, editor)
        #expect(params["server"]?["tls"]?["ca"]?.stringValue == pem + pem && params["server"]?["ca_name"] == "two.pem")
        let saved = try row(store, "stock", of: "pg1")
        #expect(saved.tls?.ca?.words == "two.pem · 2 certificates")
        let again = try form(store, editing: "stock")
        #expect(again.draft.caWords == "two.pem · 2 certificates" && again.draft.input().tls == ServerTlsInput(mode: "ca"))
        // Another way of checking leaves the file behind.
        again.draft.certificate = "public"
        #expect(again.draft.input().tls == ServerTlsInput(mode: "public"))
    }
}

private actor Ran {
    private(set) var all: [[String]] = []
    func take(_ argv: [String], answer: String?) -> String? { all.append(argv); return answer }
}

private final class RecordingViewState: ViewStateStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var state: ViewState?
    func load() -> ViewState? { lock.withLock { state } }
    func save(_ state: ViewState) { lock.withLock { self.state = state } }
}
