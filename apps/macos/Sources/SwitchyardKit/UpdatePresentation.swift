import Foundation

/// Numeric version comparison for `1.2.3`, `v1.2.3`, `1.2.3-beta.1` and `1.2.3+build`.
/// Anything that is not a version compares as "not newer", so an odd string never triggers a restart.
public enum AppVersion {
    private struct Parsed { var numbers: [Int]; var prerelease: [String] }

    private static func parse(_ raw: String) -> Parsed? {
        var s = raw.trimmingCharacters(in: .whitespaces)
        if s.hasPrefix("v") || s.hasPrefix("V") { s.removeFirst() }
        if let plus = s.firstIndex(of: "+") { s = String(s[..<plus]) }
        var pre: [String] = []
        if let dash = s.firstIndex(of: "-") {
            pre = s[s.index(after: dash)...].split(separator: ".").map(String.init)
            s = String(s[..<dash])
        }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        let numbers = parts.compactMap { Int($0) }
        guard !parts.isEmpty, numbers.count == parts.count else { return nil }
        return Parsed(numbers: numbers, prerelease: pre)
    }

    public static func isNewer(_ a: String, than b: String) -> Bool {
        guard let x = parse(a), let y = parse(b) else { return false }
        for i in 0..<max(x.numbers.count, y.numbers.count) {
            let l = i < x.numbers.count ? x.numbers[i] : 0
            let r = i < y.numbers.count ? y.numbers[i] : 0
            if l != r { return l > r }
        }
        // Same numbers: a release is newer than its own pre-release.
        if x.prerelease.isEmpty != y.prerelease.isEmpty { return x.prerelease.isEmpty }
        for (l, r) in zip(x.prerelease, y.prerelease) where l != r {
            if let li = Int(l), let ri = Int(r) { return li > ri }
            return l > r
        }
        return x.prerelease.count > y.prerelease.count
    }

    /// The running app's own version (`CFBundleShortVersionString`); nil outside a bundle.
    public static var current: String? {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
    }
}

/// Remembers the version the app already restarted itself for, so it never does so twice.
public protocol UpdateRelaunchRecording: Sendable {
    func lastRelaunchedVersion() -> String?
    func recordRelaunch(version: String)
}

public struct UserDefaultsRelaunchRecord: UpdateRelaunchRecording, @unchecked Sendable {
    private let defaults: UserDefaults
    private let key = "switchyard.relaunchedForVersion"
    public init(defaults: UserDefaults = .standard) { self.defaults = defaults }
    public func lastRelaunchedVersion() -> String? { defaults.string(forKey: key) }
    public func recordRelaunch(version: String) { defaults.set(version, forKey: key) }
}

/// What the update banner and the update controls show, decided here and not in the views.
public struct UpdatePresentation: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case none, available, downloading, installing, failed, blocked, restarting, updated }

    public private(set) var kind: Kind = .none
    public private(set) var title = ""
    public private(set) var detail: String?
    /// 0 to 100 while downloading, when Core reports it.
    public private(set) var percent: Int?
    public private(set) var showsUpdateNow = false
    public private(set) var showsTryAgain = false
    public private(set) var showsWhatsNew = false
    public private(set) var showsLater = false
    public private(set) var showsRestart = false
    /// False while the update runs: the buttons stay visible but cannot be pressed.
    public private(set) var controlsEnabled = true
    /// The release page, only when it is an https link.
    public private(set) var releaseURL: URL?
    /// Release notes (untrusted Markdown).
    public private(set) var notes: String?
    /// One line for Settings, which keeps showing an update that "Later" hid from the banner.
    public private(set) var settingsSummary = ""

    public init(status: UpdateStatus?, supported: Bool?, dismissedVersion: String?, restarting: Bool, updatedTo: String?) {
        guard supported != false else { return }
        if restarting {
            kind = .restarting; title = "Switchyard is restarting…"; controlsEnabled = false
            settingsSummary = title
            return
        }
        if let updatedTo {
            kind = .updated; title = "Switchyard was updated to \(updatedTo)"; showsRestart = true
            settingsSummary = title
            return
        }
        guard let status else { return }
        let offer = status.available
        let name = offer.map { "Switchyard \($0.version)" } ?? "Switchyard"
        releaseURL = offer.flatMap { Self.httpsURL($0.url) }
        notes = offer.map(\.notes).flatMap { $0.isEmpty ? nil : $0 }
        showsWhatsNew = notes != nil || releaseURL != nil

        switch status.phase {
        case .downloading:
            kind = .downloading; title = "Downloading \(name)"; controlsEnabled = false
            percent = status.progress.map { min(max($0, 0), 100) }
            detail = percent.map { "\($0)%" }
            showsUpdateNow = true; showsWhatsNew = false
            settingsSummary = "Downloading \(name)…"
            return
        case .installing:
            kind = .installing; title = "Installing…"; detail = "macOS asks for your password."; controlsEnabled = false
            showsUpdateNow = true; showsWhatsNew = false
            settingsSummary = "Installing \(name)…"
            return
        case .checking:
            settingsSummary = "Checking…"
        case .idle:
            break
        }

        guard let offer else {
            if status.phase == .idle { settingsSummary = "Switchyard is up to date." }
            showsWhatsNew = false
            return
        }
        if status.phase == .idle { settingsSummary = "\(name) is available." }
        if let dismissedVersion, !AppVersion.isNewer(offer.version, than: dismissedVersion) {
            showsWhatsNew = false; releaseURL = nil; notes = nil
            return
        }
        guard status.phase == .idle else { return }
        showsLater = true
        title = "\(name) is available"
        if let blocker = status.blocker, !blocker.isEmpty {
            kind = .blocked; detail = blocker
        } else if let error = status.error, !error.isEmpty {
            kind = .failed; title = "\(name) did not install"; detail = error; showsTryAgain = true
        } else {
            kind = .available; showsUpdateNow = true
            if offer.size > 0 { detail = ByteCountFormatter.string(fromByteCount: Int64(offer.size), countStyle: .file) }
        }
    }

    /// Anything but a plain https link is dropped: the URL comes from release data.
    static func httpsURL(_ raw: String) -> URL? {
        guard let url = URL(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              url.scheme?.lowercased() == "https", let host = url.host, !host.isEmpty else { return nil }
        return url
    }
}
