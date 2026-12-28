import Foundation

/// How the owner's own shell is started in a plain terminal.
public enum PlainShell {
    /// The login shell of the account; what SHELL says when the account names none; else /bin/zsh.
    public static func path(account: String? = accountShell(),
                            environment: [String: String] = ProcessInfo.processInfo.environment) -> String {
        if let account, !account.isEmpty { return account }
        if let shell = environment["SHELL"], !shell.isEmpty { return shell }
        return "/bin/zsh"
    }

    /// pw_shell from getpwuid(getuid()); nil when missing or empty.
    public static func accountShell() -> String? {
        guard let entry = getpwuid(getuid()), let shell = entry.pointee.pw_shell else { return nil }
        let value = String(cString: shell)
        return value.isEmpty ? nil : value
    }

    /// Without the variables that belong to an agent: an app that was itself opened from an agent's terminal would
    /// hand that agent's identity on. SWITCHYARD_SOCKET stays, because `yard` finds Switchyard with it.
    public static func environment(inherited: [String: String] = ProcessInfo.processInfo.environment) -> [String: String] {
        inherited.filter { !$0.key.hasPrefix("SWITCHYARD_") || $0.key == "SWITCHYARD_SOCKET" }
    }

    /// Where it starts; nil when the folder is not there (or is a file). A leading "~" is expanded.
    public static func existingFolder(_ path: String) -> String? {
        let expanded = (path as NSString).expandingTildeInPath
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: expanded, isDirectory: &isDirectory), isDirectory.boolValue else {
            return nil
        }
        return expanded
    }
}
