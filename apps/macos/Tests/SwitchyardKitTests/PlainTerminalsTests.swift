import Foundation
import Testing
@testable import SwitchyardKit

private final class MemoryTerminalStore: PlainTerminalStoring, @unchecked Sendable {
    var saved: [PlainTerminal]
    init(_ saved: [PlainTerminal] = []) { self.saved = saved }
    func load() -> [PlainTerminal] { saved }
    func save(_ list: [PlainTerminal]) { saved = list }
}

private let home = "/Users/owner"

@MainActor @Suite struct PlainTerminalNameTests {
    @Test func homeFolderIsNamedHomeEvenWithATrailingSlash() {
        let list = PlainTerminalList(store: nil, home: home)
        #expect(list.add(folder: home).name == "Home")
        #expect(list.add(folder: home + "/").name == "Home 2")
        #expect(list.add().name == "Home 3")
    }

    @Test func folderNameIsItsLastPart() {
        let list = PlainTerminalList(store: nil, home: home)
        #expect(list.add(folder: "/Users/owner/code/api/").name == "api")
        #expect(list.add(folder: "/Users/owner/code/api").name == "api 2")
        #expect(list.add(folder: "/Users/owner/code/api").name == "api 3")
    }

    @Test func rootIsNamedSlash() {
        let list = PlainTerminalList(store: nil, home: home)
        #expect(list.add(folder: "/").name == "/")
    }

    @Test func freedNameIsReusedFirst() {
        let list = PlainTerminalList(store: nil, home: home)
        let first = list.add(folder: "/a/api")
        _ = list.add(folder: "/b/api")
        _ = list.add(folder: "/c/api")
        list.remove(first.id)
        #expect(list.add(folder: "/d/api").name == "api")
        #expect(list.all.map(\.name) == ["api 2", "api 3", "api"])
    }

    @Test func newTerminalsAreAppendedAndSaved() {
        let store = MemoryTerminalStore()
        let list = PlainTerminalList(store: store, home: home)
        let added = list.add(folder: "/x/one")
        #expect(list.all.last == added)
        #expect(store.saved == list.all)
        #expect(UUID(uuidString: added.id) != nil)
    }
}

@MainActor @Suite struct PlainTerminalListTests {
    @Test func renameTrimsTheName() {
        let list = PlainTerminalList(store: nil, home: home)
        let id = list.add(folder: "/x/api").id
        list.rename(id, to: "  backend  ")
        #expect(list.terminal(id)?.name == "backend")
    }

    @Test func emptyRenameChangesNothing() {
        let store = MemoryTerminalStore()
        let list = PlainTerminalList(store: store, home: home)
        let id = list.add(folder: "/x/api").id
        list.rename(id, to: "   ")
        #expect(list.terminal(id)?.name == "api")
        #expect(store.saved == list.all)
    }

    @Test func setFolderKeepsTheName() {
        let list = PlainTerminalList(store: nil, home: home)
        let id = list.add(folder: "/x/api").id
        list.setFolder(id, "/y/other")
        #expect(list.terminal(id)?.folder == "/y/other")
        #expect(list.terminal(id)?.name == "api")
    }

    @Test func loadsSavedListAtOnce() {
        let saved = [PlainTerminal(id: "a", name: "api", folder: "/x/api")]
        let list = PlainTerminalList(store: MemoryTerminalStore(saved), home: home)
        #expect(list.all == saved)
    }
}

@Suite struct UserDefaultsPlainTerminalStoreTests {
    private func withDefaults(_ body: (UserDefaults) throws -> Void) rethrows {
        let name = "sy-plain-terminals-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: name)!
        defer { defaults.removePersistentDomain(forName: name) }
        try body(defaults)
    }

    @Test func savedListLoadsAgainAfterRestart() throws {
        try withDefaults { defaults in
            let terminal = PlainTerminal(id: UUID().uuidString, name: "api", folder: "/x/api")
            UserDefaultsPlainTerminalStore(defaults: defaults).save([terminal])
            #expect(UserDefaultsPlainTerminalStore(defaults: defaults).load() == [terminal])
        }
    }

    @Test func unreadableDataLoadsAsEmpty() throws {
        try withDefaults { defaults in
            defaults.set(Data("not json".utf8), forKey: "switchyard.terminals")
            #expect(UserDefaultsPlainTerminalStore(defaults: defaults).load().isEmpty)
        }
    }

    @Test func savedJSONHasOnlyIdNameAndFolder() throws {
        try withDefaults { defaults in
            let terminal = PlainTerminal(id: "a", name: "api", folder: "/x/api")
            UserDefaultsPlainTerminalStore(defaults: defaults).save([terminal])
            let data = try #require(defaults.data(forKey: "switchyard.terminals"))
            let object = try #require(try JSONSerialization.jsonObject(with: data) as? [[String: Any]])
            #expect(object.count == 1)
            #expect(Set(object[0].keys) == ["id", "name", "folder"])
        }
    }
}
