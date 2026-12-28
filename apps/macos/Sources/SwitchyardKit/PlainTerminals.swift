import Foundation

/// A terminal of the owner's own, not an agent. Only this is saved, never what was typed or shown.
public struct PlainTerminal: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public var name: String
    public var folder: String
}

public protocol PlainTerminalStoring: Sendable {
    func load() -> [PlainTerminal]
    func save(_ list: [PlainTerminal])
}

public struct UserDefaultsPlainTerminalStore: PlainTerminalStoring, @unchecked Sendable {
    private let defaults: UserDefaults
    private let key: String
    public init(defaults: UserDefaults = .standard, key: String = "switchyard.terminals") {
        self.defaults = defaults; self.key = key
    }
    public func load() -> [PlainTerminal] {
        defaults.data(forKey: key).flatMap { try? JSONDecoder().decode([PlainTerminal].self, from: $0) } ?? []
    }
    public func save(_ list: [PlainTerminal]) {
        if let data = try? JSONEncoder().encode(list) { defaults.set(data, forKey: key) }
    }
}

@MainActor @Observable public final class PlainTerminalList {
    public private(set) var all: [PlainTerminal]
    private let store: (any PlainTerminalStoring)?
    private let home: String

    public init(store: (any PlainTerminalStoring)?, home: String = NSHomeDirectory()) {
        self.store = store
        self.home = home
        all = store?.load() ?? []
    }

    @discardableResult
    public func add(folder: String? = nil) -> PlainTerminal {
        let path = folder ?? home
        let terminal = PlainTerminal(id: UUID().uuidString, name: uniqueName(for: baseName(of: path)), folder: path)
        all.append(terminal)
        save()
        return terminal
    }

    public func rename(_ id: String, to name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let index = all.firstIndex(where: { $0.id == id }) else { return }
        all[index].name = trimmed
        save()
    }

    public func setFolder(_ id: String, _ folder: String) {
        guard let index = all.firstIndex(where: { $0.id == id }) else { return }
        all[index].folder = folder
        save()
    }

    public func remove(_ id: String) {
        all.removeAll { $0.id == id }
        save()
    }

    public func terminal(_ id: String) -> PlainTerminal? {
        all.first { $0.id == id }
    }

    private func save() {
        store?.save(all)
    }

    private func baseName(of folder: String) -> String {
        let path = withoutTrailingSlash(folder)
        if path == withoutTrailingSlash(home) { return "Home" }
        return path.split(separator: "/").last.map(String.init) ?? "/"
    }

    // The first free name: the base, then " 2", " 3" and so on. A name freed by remove() is reused.
    private func uniqueName(for base: String) -> String {
        let taken = Set(all.map(\.name))
        guard taken.contains(base) else { return base }
        var number = 2
        while taken.contains("\(base) \(number)") { number += 1 }
        return "\(base) \(number)"
    }

    private func withoutTrailingSlash(_ path: String) -> String {
        var trimmed = path
        while trimmed.count > 1 && trimmed.hasSuffix("/") { trimmed.removeLast() }
        return trimmed
    }
}
