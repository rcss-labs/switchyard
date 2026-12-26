import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The page "Telemetry" without its views: what is read from Core, what it says, and what a save sends.
@MainActor @Suite(.serialized) struct TelemetryTests {
    /// The fixture Core's own types are checked against (crates/proto/tests/fixtures/telemetry.json).
    private func fixture(_ part: String) throws -> JSONValue {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let data = try Data(contentsOf: root.appendingPathComponent("crates/proto/tests/fixtures/telemetry.json"))
        return try #require(try CoreJSON.decoder.decode(JSONValue.self, from: data)[part])
    }

    private func read<T: Decodable>(_ type: T.Type, _ value: JSONValue) throws -> T {
        try CoreJSON.decoder.decode(type, from: try CoreJSON.encoder.encode(value))
    }

    private func status(_ fields: [String: JSONValue]) throws -> TelemetryStatus {
        try read(TelemetryStatus.self, .object(fields))
    }

    private func loaded(offered: Bool = true) async throws -> (FakeCoreServer, AppStore, TelemetryPageModel) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        if offered { server.offerTelemetry() }
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        let model = TelemetryPageModel()
        await model.detect(store.client)
        return (server, store, model)
    }

    @Test func settingsReadAsTheFixture() throws {
        let settings = try read(TelemetrySettings.self, try fixture("settings"))
        #expect(settings.on && settings.names.agents && !settings.names.customTools)
        #expect(settings.own.claude == "auto" && settings.own.codex == "leave")
        #expect(try JSONValue(encoding: settings) == fixture("settings"))
        #expect(try read(CoreSettings.self, ["telemetry": try fixture("settings")]).telemetry == settings)
        #expect(try read(CoreSettings.self, [:]).telemetry == nil)
        // What is left out takes the value of a new installation.
        #expect(try read(TelemetrySettings.self, [:]) == TelemetrySettings())
        #expect(TelemetrySettings().endpoint == "http://localhost:4318" && !TelemetrySettings().on)

        let status = try read(TelemetryStatus.self, try fixture("status"))
        #expect(status.state == "waiting" && status.figures == 212 && status.lastAnswer == "200" && !status.withoutNames)
        #expect(status.lastSentAt != nil && status.nextTryAt != nil)
        #expect(status.tools.map(\.agent) == ["claude", "codex"] && status.tools[0].leaves == ["tokens", "cost"])
        #expect(try read(TelemetryPreview.self, try fixture("preview")).path == "/v1/metrics")
        #expect(try read(TelemetryTested.self, try fixture("tested")).ok)
    }

    @Test func aWordOfANewerVersionIsKept() throws {
        let settings = try read(TelemetrySettings.self, ["own": ["claude": "ask"]])
        #expect(settings.own.claude == "ask" && settings.own.codex == "auto")
        #expect(try JSONValue(encoding: settings)["own"]?["claude"] == "ask")
        let choices = TelemetryPageModel.ownChoices(current: "auto", stored: "ask")
        #expect(choices.map(\.word) == ["auto", "send", "leave", "ask"] && choices.last?.label == "ask")
        #expect(TelemetryPageModel.ownChoices(current: "auto", stored: "auto").map(\.label) == ["By itself", "Send anyway", "Leave out"])

        // A tool and a state this app has never heard of.
        let newer = try status(["state": "paused", "tools": [["agent": "zeta", "sends_itself": false, "why": "", "leaves": []]]])
        let model = TelemetryPageModel()
        model.took(newer)
        #expect(model.statusLine(now: Date()) == "paused")
        #expect(model.toolLines(try #require(newer.tools.first)).name == "zeta")
    }

    @Test func thePageIsOfferedOnlyWithTheCapability() async throws {
        #expect(!SettingsPage.shown(templates: true, disk: true).contains(.telemetry))
        #expect(SettingsPage.shown(templates: true, disk: true, telemetry: true).suffix(3) == [.obsidian, .telemetry, .disk])
        #expect(SettingsPage.chosen("Telemetry", templates: true, disk: true) == .general)
        #expect(SettingsPage.chosen("Telemetry", templates: true, disk: true, telemetry: true) == .telemetry)

        let (without, older, unsupported) = try await loaded(offered: false)
        defer { older.stop(); without.stop() }
        #expect(!unsupported.supported)
        await unsupported.reload(older.client)
        #expect(!without.receivedMethods.contains("telemetry.status"))

        let (server, store, model) = try await loaded()
        defer { store.stop(); server.stop() }
        #expect(model.supported)
        await model.reload(store.client)
        #expect(model.status?.state == "off")
    }

    @Test func theStatusLineSaysEachState() throws {
        let zone = try #require(TimeZone(identifier: "UTC"))
        let now = try #require(CoreJSON.parseDate("2026-12-26T15:00:00Z"))
        let model = TelemetryPageModel()
        func line(_ fields: [String: JSONValue]) throws -> String {
            model.took(try status(fields))
            return model.statusLine(now: now, timeZone: zone)
        }
        #expect(model.statusLine(now: now, timeZone: zone) == "")
        #expect(try line(["state": "off", "last_answer": "200"]) == "Off. Nothing is sent.")
        #expect(try line(["state": "ok"]) == "On. Nothing was sent yet.")
        let sent: JSONValue = "2026-12-26T14:05:10Z", next: JSONValue = "2026-12-26T14:06:10Z"
        #expect(try line(["state": "ok", "last_sent_at": sent, "figures": 212, "last_answer": "200"])
            == "Last sent 14:05:10 · 212 figures · the collector said 200")
        #expect(try line(["state": "ok", "last_sent_at": "2026-12-25T14:05:10Z", "figures": 1]) == "Last sent 25 Dec 14:05:10 · 1 figure")
        #expect(try line(["state": "waiting", "next_try_at": next]) == "Waiting to send again · next try 14:06:10")
        #expect(try line(["state": "problem", "last_sent_at": sent, "figures": 3, "last_answer": "401"])
            == "Problem · last sent 14:05:10 · 3 figures · the collector said 401")
        // The collector's words stay on one line.
        #expect(try line(["state": "problem", "last_answer": "400\nno"]) == "Problem · the collector said 400\\nno")
    }

    @Test func aToolThatSendsItsOwnSaysWhatIsLeftOut() {
        let model = TelemetryPageModel()
        func lines(_ agent: String, _ sends: Bool, _ why: String, _ leaves: [String]) -> TelemetryToolLines {
            model.toolLines(TelemetryTool(agent: agent, sendsItself: sends, why: why, leaves: leaves))
        }
        let claude = lines("claude", true, "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY", ["tokens", "cost"])
        #expect(claude.name == "Claude Code")
        #expect(claude.says == "sends its own (settings.json: CLAUDE_CODE_ENABLE_TELEMETRY)")
        #expect(claude.leaves == "Tokens and cost left out")
        let codex = lines("codex", false, "", [])
        #expect(codex.name == "Codex" && codex.says == "does not send its own" && codex.leaves == nil)
        #expect(lines("claude", true, "", ["tokens", "cost", "tool_calls"]).leaves == "Tokens, cost and tool calls and subagents left out")
        #expect(lines("codex", true, "", ["tool_calls"]).leaves == "Tool calls left out")
    }

    @Test func aSaveSendsTelemetryAndNothingElse() async throws {
        let (server, store, _) = try await loaded()
        defer { store.stop(); server.stop() }
        var draft = store.settings
        TelemetryPageModel.put(TelemetryPageModel.draft(of: draft), into: &draft)
        #expect(draft == store.settings, "a look at the page changes nothing")

        var telemetry = TelemetryPageModel.draft(of: draft)
        telemetry.on = true
        telemetry.names.repositories = true
        TelemetryPageModel.put(telemetry, into: &draft)
        store.settingsDrafts.edit(.telemetry, draft, stored: store.settings)
        #expect(store.hasUnsaved(.telemetry))
        await store.save(.telemetry)
        #expect(server.state.savedSettingsKeys.last == ["telemetry"])
        #expect(store.settings.telemetry == telemetry && !store.hasUnsaved(.telemetry))

        // Core's sentence stays with the page, and nothing is saved.
        telemetry.endpoint = "http://example.com"
        TelemetryPageModel.put(telemetry, into: &draft)
        store.settingsDrafts.edit(.telemetry, draft, stored: store.settings)
        await store.save(.telemetry)
        let bar = store.settingsDrafts.bar(.telemetry, stored: store.settings)
        #expect(TelemetryPageModel.addressProblem(bar) == "Use https, or http to this computer.")
        #expect(store.settings.telemetry?.endpoint == "http://localhost:4318")
        #expect(TelemetryPageModel.addressProblem(SaveBarState(text: "You have unsaved changes", bad: false)) == nil)
    }

    /// Switched off elsewhere while the page holds an edit of a name: the save must not switch it on again.
    @Test func aSaveOfANameDoesNotSwitchTelemetryBackOn() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        var stored = TelemetrySettings()
        stored.on = true
        server.offerTelemetry(stored)
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var draft = store.settings
        draft.telemetry?.names.agents = true
        store.settingsDrafts.edit(.telemetry, draft, stored: store.settings)
        stored.on = false
        server.offerTelemetry(stored) // no event: the app has not heard of it
        await store.save(.telemetry)
        #expect(store.settings.telemetry?.on == false)
        #expect(store.settings.telemetry?.names.agents == true)
    }

    @Test func keysOfANewerCoreAreKeptAndEachFieldIsRebased() throws {
        let old = try read(TelemetrySettings.self, ["sampling": 5, "names": ["tickets": true]])
        #expect(try JSONValue(encoding: old)["sampling"] == 5)
        var draft = old
        draft.names.hosts = true
        draft.own.codex = "leave"
        #expect(try JSONValue(encoding: draft)["names"]?["tickets"] == true)
        var new = old
        new.endpoint = "https://otel.example.com"
        new.names.agents = true
        new.own.claude = "send"
        let merged = draft.rebased(from: old, onto: new)
        #expect(merged.endpoint == "https://otel.example.com" && merged.names.agents && merged.names.hosts)
        #expect(merged.own.claude == "send" && merged.own.codex == "leave")
        #expect(try JSONValue(encoding: merged)["sampling"] == 5)
    }

    /// An address stored by another version that Core would refuse today must not keep telemetry on.
    @Test func aStoredAddressThatIsRefusedDoesNotBlockSwitchingOff() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        var stored = TelemetrySettings()
        stored.on = true
        stored.endpoint = "http://example.com"
        server.offerTelemetry(stored)
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var new = store.settings
        new.telemetry?.on = false
        #expect(await store.saveSettings(new))
        #expect(store.settings.telemetry?.on == false && store.settings.telemetry?.endpoint == "http://example.com")
    }

    @Test func aRefusedTypedAddressDoesNotKeepTelemetryOn() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        var stored = TelemetrySettings()
        stored.on = true
        server.offerTelemetry(stored)
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server); store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var draft = store.settings
        draft.telemetry?.on = false
        draft.telemetry?.endpoint = "http://example.com"
        draft.telemetry?.names.hosts = true
        store.settingsDrafts.edit(.telemetry, draft, stored: store.settings)
        await store.save(.telemetry)
        #expect(store.settings.telemetry?.on == false && store.settings.telemetry?.names.hosts == true)
        #expect(store.settings.telemetry?.endpoint == "http://localhost:4318")
        #expect(store.hasUnsaved(.telemetry), "the typed address stays in the field")
        #expect(store.settingsDrafts.bar(.telemetry, stored: store.settings)?.text == "Switched off. The address was not saved.")
        #expect(store.toast == nil && store.settingsError == nil)
    }

    @Test func aRefusedAddressStaysWithItsReasonWhileTelemetryIsOff() async throws {
        let (server, store, _) = try await loaded()
        defer { store.stop(); server.stop() }
        var draft = store.settings
        draft.telemetry?.endpoint = "http://example.com"
        store.settingsDrafts.edit(.telemetry, draft, stored: store.settings)
        await store.save(.telemetry)
        #expect(store.hasUnsaved(.telemetry), "what was typed stays")
        #expect(store.settingsDrafts.bar(.telemetry, stored: store.settings)?.text == "Use https, or http to this computer.")
        #expect(store.settings.telemetry?.endpoint == "http://localhost:4318")
    }

    @Test func aLongPreviewIsCutForTheViewOnly() {
        let short = TelemetryPageModel.shownBody("{}")
        #expect(short.text == "{}" && !short.cut)
        let long = TelemetryPageModel.shownBody(String(repeating: "x", count: 1_000_000))
        #expect(long.text.count == TelemetryPageModel.previewLimit && long.cut)
    }

    @Test func testAndPreviewSayWhatCameBack() async throws {
        let (server, store, model) = try await loaded()
        defer { store.stop(); server.stop() }
        await model.test(store.client)
        #expect(model.answer == "The collector said 200 {}" && !model.testing)
        model.saved()
        #expect(model.answer == nil, "what was tested was the address as it was")
        server.telemetry.tested = TelemetryTested(ok: false, answer: "404 page not found")
        await model.test(store.client)
        #expect(model.answer == "The test failed: 404 page not found")

        server.telemetry.body = "{\"resourceMetrics\":[ ]}"
        await model.showPreview(store.client)
        #expect(model.preview == .built(TelemetryPreview(path: "/v1/metrics", body: "{\"resourceMetrics\":[ ]}")))
        model.closePreview()
        #expect(model.preview == nil)
    }

    @Test func theStatusIsAskedOnlyWhileItIsWatched() async throws {
        let (server, store, _) = try await loaded()
        defer { store.stop(); server.stop() }
        let model = TelemetryPageModel(every: .milliseconds(30))
        await model.detect(store.client)
        func asked() -> Int { server.receivedMethods.filter { $0 == "telemetry.status" }.count }
        #expect(asked() == 0)
        let shown = Task { await model.watch(store.client) }
        #expect(await waitUntil { asked() >= 3 })
        shown.cancel()
        await shown.value
        let after = asked()
        try await Task.sleep(for: .milliseconds(150))
        #expect(asked() == after)
    }
}
