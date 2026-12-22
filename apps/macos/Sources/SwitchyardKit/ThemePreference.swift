import Foundation

/// System, light or dark, kept in the client's own defaults.
public enum ThemePreference: String, CaseIterable, Identifiable, Sendable {
    case system = "System", light = "Light", dark = "Dark"
    public var id: String { rawValue }
    public static let defaultsKey = "app.theme"

    public static func load(from defaults: UserDefaults = .standard) -> ThemePreference {
        defaults.string(forKey: defaultsKey).flatMap(ThemePreference.init(rawValue:)) ?? .system
    }
    public func save(to defaults: UserDefaults = .standard) { defaults.set(rawValue, forKey: Self.defaultsKey) }
}
