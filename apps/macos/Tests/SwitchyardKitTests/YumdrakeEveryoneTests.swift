import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The choice "Only my failures" or "Failures from all users" on the Yumdrake card, against the fake Core.
@MainActor @Suite(.serialized) struct YumdrakeEveryoneTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func anOlderCoreHasNoChoiceAndItIsNeverSentOne() throws {
        let old = try CoreJSON.decoder.decode(CoreSettings.self, from: Data(#"{"suggest_workspace":true}"#.utf8))
        #expect(old.yumdrakeEveryone == nil && !old.yumdrakeChoiceShown)
        #expect(try JSONValue(encoding: old)["yumdrake_everyone"] == nil)
    }

    @Test func aCoreWithTheSettingShowsItsValue() throws {
        let on = try CoreJSON.decoder.decode(CoreSettings.self, from: Data(#"{"enabled_sources":["yumdrake"],"yumdrake_everyone":true}"#.utf8))
        #expect(on.yumdrakeEveryone == true && on.yumdrakeChoiceShown)
        #expect(on.yumdrakeChoiceEnabled, "disabled while the source is off, enabled while it is on")
        #expect(try JSONValue(encoding: on)["yumdrake_everyone"] == .bool(true))
        var off = on
        off.enabledSources = []
        #expect(off.yumdrakeChoiceShown && !off.yumdrakeChoiceEnabled)
    }

    @Test func aChangedChoiceIsSentAndCoreSetsTheMoment() async throws {
        let (server, store) = try await loaded { $0.setYumdrakeEveryoneSetting(false) }
        defer { store.stop(); server.stop() }
        store.settingsDrafts.edit(.sources, changed(store) { $0.yumdrakeEveryone = true }, stored: store.settings)
        await store.save(.sources)
        #expect(server.state.savedSettingsKeys.last == ["yumdrake_everyone"], "only the choice; never the moment, which is Core's")
        #expect(server.state.settings.yumdrakeEveryone == true && store.settings.yumdrakeEveryone == true)
        #expect(store.settingsError == nil)
    }

    @Test func savingSomethingElseSendsNoChoice() async throws {
        let (server, store) = try await loaded { $0.setYumdrakeEveryoneSetting(false) }
        defer { store.stop(); server.stop() }
        var new = store.settings
        new.pollIntervalSeconds = 60
        #expect(await store.saveSettings(new))
        #expect(server.state.savedSettingsKeys.last == ["poll_interval_seconds"])
    }

    @Test func anOlderCoreIsNeverSentTheChoice() async throws {
        let (server, store) = try await loaded { $0.setYumdrakeEveryoneSetting(nil) }
        defer { store.stop(); server.stop() }
        #expect(store.settings.yumdrakeEveryone == nil)
        var new = store.settings
        new.pollIntervalSeconds = 60
        #expect(await store.saveSettings(new))
        #expect(server.state.savedSettingsKeys.last == ["poll_interval_seconds"])
    }

    @Test func aRefusedChoiceChangesNothingAndShowsTheReasonOnTheSaveBar() async throws {
        let (server, store) = try await loaded { $0.setYumdrakeEveryoneSetting(false); $0.everyoneRefusal = "Yumdrake is not connected." }
        defer { store.stop(); server.stop() }
        store.settingsDrafts.edit(.sources, changed(store) { $0.yumdrakeEveryone = true }, stored: store.settings)
        await store.save(.sources)
        #expect(store.settings.yumdrakeEveryone == false && server.state.settings.yumdrakeEveryone == false)
        #expect(store.settingsDrafts.bar(.sources, stored: store.settings)?.text.contains("Yumdrake is not connected.") == true)
    }

    @Test func theEmptyInboxSaysWhoseRunsItShows() async throws {
        let (server, store) = try await loaded { $0.setYumdrakeEveryoneSetting(false) }
        defer { store.stop(); server.stop() }
        #expect(store.emptyInboxWords.contains("your failed Yumdrake runs"))
        var everyone = store.settings
        everyone.yumdrakeEveryone = true
        #expect(await store.saveSettings(everyone))
        #expect(store.emptyInboxWords.contains("failed Yumdrake runs") && !store.emptyInboxWords.contains("your failed"))
    }

    private func changed(_ store: AppStore, _ edit: (inout CoreSettings) -> Void) -> CoreSettings {
        var copy = store.settings
        edit(&copy)
        return copy
    }

    @Test func aRunOfSomebodyElseNamesThemInTheList() throws {
        func item(_ source: String, _ chips: String) throws -> SourceItem {
            try CoreJSON.decoder.decode(SourceItem.self, from: Data(#"""
            {"id":"i","source":"\#(source)","external_id":"yum.example.com/2/12","url":"","title":"t","body":"","status":"failed","seen":false,
             "dismissed":false,"changes":[],"updated_at":"2026-12-30T10:00:00Z","detail":{"type_label":"Deploy","chips":[\#(chips)]}}
            """#.utf8))
        }
        let failed = #"{"text":"Failed","tone":"bad"}"#, name = #"{"text":"Bo Example","tone":"neutral"}"#
        #expect(try item("yumdrake", "\(failed),\(name)").startedBy == "Bo Example")
        #expect(try item("yumdrake", failed).startedBy == nil)
        #expect(try item("jira", "\(failed),\(name)").startedBy == nil)
    }
}
