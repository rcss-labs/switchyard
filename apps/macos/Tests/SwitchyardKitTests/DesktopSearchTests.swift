import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

// docs/api.md, "Desktop search". The addresses and places are the table every reader is tested with.

private struct Fixture: Decodable {
    struct Case: Decodable { var address: String?; var text: String?; var kind: String; var id: String? }
    struct Places: Decodable { var good: [Case]; var bad: [String] }
    struct Addresses: Decodable { var good: [Case]; var bad: [String] }
    var places: Places
    var addresses: Addresses

    static func read() throws -> Fixture {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { url.deleteLastPathComponent() }
        url.appendPathComponent("crates/proto/tests/fixtures/launcher.json")
        return try JSONDecoder().decode(Fixture.self, from: Data(contentsOf: url))
    }
}

private func expected(_ kind: String, _ id: String?, text: String = "") -> OpenPlace? {
    switch kind {
    case "agent": id.map(OpenPlace.agent)
    case "ask": id.map(OpenPlace.ask)
    case "item": id.map(OpenPlace.item)
    case "new": .new(text: text)
    case "questions": .questions
    case "show": .show
    default: nil
    }
}

private func opened(_ address: String) throws -> OpenPlace {
    OpenPlace(address: try #require(URL(string: address), "\(address)"))
}

/// The text a `new` address carries, as its place keeps it.
private func text(of address: String) throws -> String {
    guard case .new(let text) = try opened(address) else { Issue.record("not a new address: \(address)"); return "" }
    return text
}

private let marker = "zz-marker-7c1d"
private let on = LauncherSettings(agents: true, inbox: false)
private let withInbox = LauncherSettings(agents: true, inbox: true)
private let off = LauncherSettings(agents: false, inbox: true)

private func agent(_ id: String, _ name: String, state: SessionState = .running, item: String? = nil,
                   repo: String? = "/src/webshop", branch: String? = nil) -> Session {
    Session(id: id, name: name, sourceItemId: item, repoPath: repo, branch: branch, state: state,
            createdAt: Date(timeIntervalSince1970: 0))
}

private func ticket(_ id: String, _ title: String, source: SourceKind = .jira, external: String,
                    dismissed: Bool = false) -> SourceItem {
    SourceItem(id: id, source: source, externalId: external, url: "https://x.example/\(marker)", title: title,
               body: marker, status: marker, dismissed: dismissed, changes: [marker])
}

private struct Refused: Error {}

/// An index in memory. It can be held, so that a write is under way, and made to fail.
private actor FakeIndex: SearchIndexWriting {
    private(set) var index: [String: SearchItem] = [:]
    private(set) var calls: [String] = []
    private var held = false
    private var failing: Set<String> = []

    var names: [String] { index.values.map(\.title).sorted() }

    func hold() { held = true }
    func release() { held = false }
    func fail(_ operations: String...) { failing = Set(operations) }
    func forgetCalls() { calls = [] }

    func reached(_ call: String) async {
        for _ in 0..<1000 where !calls.contains(where: { $0.hasPrefix(call) }) { try? await Task.sleep(for: .milliseconds(5)) }
    }

    private func begin(_ name: String, _ call: String) async throws {
        calls.append(call)
        while held { try? await Task.sleep(for: .milliseconds(5)) }
        if failing.contains(name) { throw Refused() }
    }

    func put(_ items: [SearchItem]) async throws {
        try await begin("put", "put " + items.map(\.id).joined(separator: ","))
        for item in items { index[item.id] = item }
    }

    func delete(ids: [String]) async throws {
        try await begin("delete", "delete " + ids.joined(separator: ","))
        for id in ids { index[id] = nil }
    }

    func deleteAll() async throws {
        try await begin("deleteAll", "deleteAll")
        index = [:]
    }
}

/// Long enough for a call started just now to reach the keeper.
private func settle() async { try? await Task.sleep(for: .milliseconds(50)) }

@Suite struct DesktopSearchTests {
    @Test func everyAddressOfTheFixtureIsRead() throws {
        let fixture = try Fixture.read()
        #expect(!fixture.addresses.good.isEmpty && !fixture.places.good.isEmpty && !fixture.places.bad.isEmpty)
        for good in fixture.addresses.good {
            let address = try #require(good.address)
            let place = try opened(address)
            #expect(place == expected(good.kind, good.id, text: good.text ?? ""), "\(address.prefix(80))")
        }
        for good in fixture.places.good {
            let written = try #require(good.text)
            let place = try #require(OpenPlace(place: written), "\(written)")
            #expect(place == expected(good.kind, good.id), "\(written)")
            #expect(place.place == written)
        }
        for bad in fixture.places.bad {
            #expect(OpenPlace(place: bad) == nil, "\(bad.prefix(80))")
        }
    }

    @Test func aBadAddressOnlyShowsTheWindow() throws {
        let bad = try Fixture.read().addresses.bad
        #expect(!bad.isEmpty)
        let more = [
            "switchyard://", "switchyard:agent/s1", "switchyard://agent", "switchyard://agent/s1/", "switchyard://agent//s1",
            "switchyard://agent/s1?tool=codex", "switchyard://new?text=a&project=b", "switchyard://new?template=1",
            "switchyard://new/x", "switchyard://questions/x", "switchyard://show/x", "switchyard://AGENT/s1",
            "switchyard://item/a%0Ab", "switchyard://item/%FF", "switchyard://item/" + String(repeating: "a", count: 513),
            "switchyard://agent/" + String(repeating: "a", count: 65), "switchyard://ask/a%20b",
        ]
        for address in bad + more {
            #expect(try opened(address) == .show, "\(address.prefix(80))")
        }
    }

    @Test func anItemIdIsOnePercentEncodedPathPart() throws {
        let ids = ["github:acme/webshop#12", "aws:alarm/123456789012/eu-central-1/API 5xx rate", "slack:C0:1.2",
                   "jira:ÅB-1 é", "a?b=c&d", "100%", "e\u{301}:x", ":\u{301}x"]
        for id in ids {
            let part = try #require(id.addingPercentEncoding(withAllowedCharacters: .alphanumerics))
            #expect(try opened("switchyard://item/" + part) == .item(id), "\(id)")
            #expect(OpenPlace(place: "item:" + id) == .item(id), "\(id)")
        }
    }

    @Test func aLongTextIsCutAndCleaned() throws {
        #expect(try text(of: "switchyard://new?text=%20%20a%0D%0Ab%09c%00%1B%7F%E2%80%A8d%E2%80%A9e%20%0A") == "a  b c d e")
        #expect(try text(of: "switchyard://new?text=" + String(repeating: "a", count: 5000)).unicodeScalars.count == 2000)
        // Scalar values, not Characters: "é" written as two counts two.
        let accented = try text(of: "switchyard://new?text=" + String(repeating: "e%CC%81", count: 1500))
        #expect(accented.unicodeScalars.count == 2000)
        #expect(accented.count == 1000)
        // Cut first, then no space is left at the end.
        let spaced = try text(of: "switchyard://new?text=" + String(repeating: "a", count: 1999) + "%20b")
        #expect(spaced == String(repeating: "a", count: 1999))
        #expect(try text(of: "switchyard://new") == "")
        #expect(try text(of: "switchyard://new?text=") == "")
        #expect(try text(of: "switchyard://new?text=a+b%3Dc%26d") == "a+b=c&d")
        #expect(OpenPlace(place: "new") == .new(text: ""))
    }

    @Test func itemsAreTheAgentsThatAreNotRemoved() {
        // A removed agent is in no list of sessions; every other state is indexed.
        let sessions = SessionState.allCases.map { agent("s-\($0.rawValue.replacingOccurrences(of: "_", with: "-"))", "n", state: $0) }
        #expect(searchItems(sessions: sessions, items: [], settings: on).map(\.place) == sessions.map { .agent($0.id) })

        let items = [
            ticket("jira:DO-1", "rotate", external: "DO-1"),
            ticket("slack:C1:2.3", "hello", source: .slack, external: "C1:2.3"),
        ]
        let found = searchItems(sessions: [
            agent("a", "dev mongo", item: "jira:DO-1", branch: "feat/mongo"),
            agent("b", "DO-1 dev mongo", item: "jira:DO-1", repo: "/src/deep/infra/"),
            agent("c", "C1:2.3 \u{b7} fix it", item: "slack:C1:2.3", repo: nil),
            agent("d", "lo\ngin" + String(repeating: "x", count: 200), repo: nil, branch: "main"),
        ], items: items, settings: on)
        #expect(found.map(\.title).prefix(3) == ["DO-1 dev mongo", "DO-1 dev mongo", "Slack fix it"])
        #expect(found.map(\.detail) == ["webshop \u{b7} feat/mongo", "infra", "Scratch", "Scratch \u{b7} main"])
        #expect(found.map(\.id) == ["agent:a", "agent:b", "agent:c", "agent:d"])
        #expect(found[3].title == "lo gin" + String(repeating: "x", count: 114))
    }

    @Test func anItemCarriesNoStateAndNothingOfAQuestion() {
        var session = agent("a", "login", state: .waitingOnMe, repo: "/home/\(marker)/webshop", branch: "fix")
        session.path = "/work/\(marker)"
        session.waitingReason = .question
        session.question = Question(id: marker, kind: .permission, title: marker, text: marker, detail: marker,
                                    from: marker, dialog: marker, dialogCommand: marker)
        session.lastMessage = marker
        session.failureReason = marker
        session.prUrl = "https://x.example/\(marker)"
        session.baseBranch = marker
        session.graduatedTo = marker
        session.otherAgents = [marker]
        var item = ticket("jira:DO-1", "rotate", external: "DO-1")
        session.sourceItemId = item.id
        item.sessionId = session.id

        let found = searchItems(sessions: [session], items: [item], settings: withInbox)
        #expect(found.count == 2)
        #expect(!String(describing: found).contains(marker))

        // Nothing changes with the state, so nothing is written again and nothing goes stale.
        var finished = session
        finished.state = .done
        finished.question = nil
        #expect(searchItems(sessions: [finished], items: [item], settings: withInbox) == found)
    }

    @Test func inboxItemsOnlyWithTheirSwitch() {
        let items = [
            ticket("jira:DO-1", "rotate the\ncertificates", external: "DO-1"),
            ticket("jira:DO-2", "gone", external: "DO-2", dismissed: true),
            ticket("bad\u{0}id", "no place", external: "DO-3"),
        ]
        #expect(searchItems(sessions: [], items: items, settings: on) == [])
        #expect(searchItems(sessions: [], items: items, settings: withInbox) == [
            SearchItem(id: "item:jira:DO-1", title: "rotate the certificates", detail: "Jira", place: .item("jira:DO-1"))
        ])
    }

    @Test func namesOffGivesNoItems() {
        let items = [ticket("jira:DO-1", "rotate", external: "DO-1")]
        #expect(searchItems(sessions: [agent("a", "login")], items: items, settings: off) == [])
    }

    @Test func onlyWhatChangedIsWritten() async {
        let one = searchItems(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        let two = searchItems(sessions: [agent("a", "one", state: .done), agent("b", "second"), agent("c", "three")], items: [], settings: on)
        #expect(indexChange(from: one, to: one) == IndexChange(put: [], delete: []))
        #expect(indexChange(from: one, to: two) == IndexChange(put: [two[1], two[2]], delete: []))
        #expect(indexChange(from: two, to: one) == IndexChange(put: [one[1]], delete: ["agent:c"]))

        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        await index.forgetCalls()
        await keeper.follow(sessions: [agent("a", "one", state: .review), agent("b", "two")], items: [], settings: on)
        #expect(await index.calls == [])
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "second")], items: [], settings: on)
        #expect(await index.calls == ["put agent:b"])
    }

    @Test func theFirstFollowClearsWhatAnEarlierRunLeft() async throws {
        let index = FakeIndex()
        try await index.put(searchItems(sessions: [agent("old", "removed while closed")], items: [], settings: on))
        await SearchIndexKeeper(writer: index).follow(sessions: [agent("a", "one")], items: [], settings: on)
        #expect(await index.names == ["one"])
    }

    @Test func aRemovedAgentIsDeleted() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        await index.forgetCalls()
        await keeper.follow(sessions: [agent("b", "two")], items: [], settings: on)
        #expect(await index.calls == ["delete agent:a"])
        #expect(await index.names == ["two"])
    }

    @Test func aFollowWithNamesOffDeletesAll() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        let items = [ticket("jira:DO-1", "rotate", external: "DO-1")]
        await keeper.follow(sessions: [agent("a", "one")], items: items, settings: withInbox)
        await keeper.follow(sessions: [agent("a", "one")], items: items, settings: off)
        #expect(await index.names == [])
        #expect(await index.calls.last == "deleteAll")
    }

    @Test func changesDuringASlowWriteAreNotLost() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        await index.forgetCalls()
        await index.hold()
        let first = Task { await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on) }
        await index.reached("put")
        let second = Task { await keeper.follow(sessions: [agent("b", "second"), agent("c", "three")], items: [], settings: on) }
        await settle()
        #expect(await index.calls == ["put agent:b"])
        await index.release()
        _ = await first.value
        _ = await second.value
        #expect(await index.names == ["second", "three"])
    }

    @Test func turningOffDeletesAllBeforeItAnswers() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        await index.forgetCalls()
        await index.hold()
        let answered = Flag()
        let off = Task { let result = await keeper.turnOff(); await answered.set(); return result }
        await index.reached("deleteAll")
        await settle()
        #expect(await answered.value == false)
        await index.release()
        #expect((try? await off.value.get()) != nil)
        #expect(await index.names == [])
    }

    @Test func turningOffDuringAWriteLeavesNoName() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [], items: [], settings: on)
        await index.forgetCalls()
        await index.hold()
        let write = Task { await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on) }
        await index.reached("put")
        let off = Task { await keeper.turnOff() }
        await settle()
        await index.release()
        _ = await write.value
        _ = await off.value
        #expect(await index.names == [])
    }

    @Test func aFollowDuringOrAfterTurnOffPutsNoName() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        await index.forgetCalls()
        await index.hold()
        let turningOff = Task { await keeper.turnOff() }
        await index.reached("deleteAll")
        // The setting is not saved yet: an event still says on.
        let during = Task { await keeper.follow(sessions: [agent("b", "two")], items: [], settings: on) }
        await settle()
        await index.release()
        _ = await turningOff.value
        _ = await during.value
        await keeper.follow(sessions: [agent("c", "three")], items: [], settings: on)
        #expect(await index.names == [])

        // Once the settings said off themselves, on is on again.
        await keeper.follow(sessions: [agent("c", "three")], items: [], settings: LauncherSettings(agents: false, inbox: false))
        await keeper.follow(sessions: [agent("c", "three")], items: [], settings: on)
        #expect(await index.names == ["three"])
    }

    @Test func turningOnAgainBringsTheNamesBack() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        // Cleared, but saving the setting failed.
        _ = await keeper.turnOff()
        await keeper.turnOn()
        #expect(await index.names == ["one"])
    }

    @Test func aFailedDeleteKeepsTheSwitchOn() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        await index.fail("deleteAll")
        let result = await keeper.turnOff()
        guard case .failure(let failure) = result else { Issue.record("turned off"); return }
        #expect(failure.message == "Could not clear the search index. Try again.")
        await index.fail()
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        #expect(await index.names == ["one", "two"])
    }

    @Test func aChangeDuringAFailedDeleteIsNotLost() async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one")], items: [], settings: on)
        await index.forgetCalls()
        await index.hold()
        await index.fail("deleteAll")
        let turningOff = Task { await keeper.turnOff() }
        await index.reached("deleteAll")
        let during = Task { await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on) }
        await settle()
        await index.release()
        _ = await turningOff.value
        await index.fail()
        _ = await during.value
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        #expect(await index.names == ["one", "two"])
    }

    @Test(arguments: ["put", "delete", "deleteAll"])
    func aFailedWriteIsTriedAgainAtTheNextChange(operation: String) async {
        let index = FakeIndex()
        let keeper = SearchIndexKeeper(writer: index)
        await keeper.follow(sessions: [agent("a", "one"), agent("b", "two")], items: [], settings: on)
        await index.fail(operation)
        let next = operation == "deleteAll" ? LauncherSettings(agents: false, inbox: false) : on
        let sessions = operation == "put" ? [agent("a", "one"), agent("b", "two"), agent("c", "three")] : [agent("a", "one")]
        await keeper.follow(sessions: sessions, items: [], settings: next)
        await index.fail()
        await keeper.follow(sessions: sessions, items: [], settings: next)
        #expect(await index.names == searchItems(sessions: sessions, items: [], settings: next).map(\.title).sorted())
    }

    @Test func settingsWithoutLauncherHaveNamesOn() throws {
        func read(_ json: String) throws -> LauncherSettings {
            try CoreJSON.decoder.decode(CoreSettings.self, from: Data(json.utf8)).launcher
        }
        #expect(try read("{}") == on)
        #expect(try read(#"{"launcher":{}}"#) == on)
        #expect(try read(#"{"launcher":{"inbox":true}}"#) == withInbox)
        #expect(try read(#"{"launcher":{"agents":false}}"#) == LauncherSettings(agents: false, inbox: false))
        var settings = CoreSettings()
        settings.launcher = off
        let sent = try CoreJSON.decoder.decode(JSONValue.self, from: CoreJSON.encoder.encode(settings))
        guard case .object(let fields) = sent else { Issue.record("not an object"); return }
        #expect(fields["launcher"] == .object(["agents": .bool(false), "inbox": .bool(true)]))
    }

    @Test func theStandInKeepsTheSwitches() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        var settings = try await client.getSettings()
        #expect(settings.launcher == on)
        settings.launcher = off
        _ = try await client.saveSettings(settings)
        #expect(try await client.getSettings().launcher == off)
        // A save of something else leaves the switches.
        _ = try await client.saveSettings(changes: ["check_for_updates": .bool(false)])
        #expect(try await client.getSettings().launcher == off)
    }
}

private actor Flag {
    private(set) var value = false
    func set() { value = true }
}
