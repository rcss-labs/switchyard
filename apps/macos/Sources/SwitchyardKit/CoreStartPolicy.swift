import Foundation

/// When the app may start the installed Core by itself.
public enum CoreStartPolicy {
    /// After an update the connection should be back within the installer's 40 s wait for launchd;
    /// when it still is not, the job is missing and the app registers it.
    public static let startAfterSeconds = 45

    /// Never on a foreign Core: an app with its own socket (tests, scenarios, snapshots) must not
    /// start the Core that the owner installed.
    public static func mayStartInstalledCore(environment: [String: String]) -> Bool {
        (environment["SWITCHYARD_SOCKET"] ?? "").isEmpty
    }

    /// Once per run, and not while an update is being installed: the old app is still open then.
    public static func startsByItself(alreadyTried: Bool, updateInstalling: Bool) -> Bool {
        !alreadyTried && !updateInstalling
    }
}
