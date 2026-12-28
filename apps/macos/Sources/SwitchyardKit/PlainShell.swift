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

    /// The command: the shell as a login shell, without the variables that belong to an agent.
    /// An app that was itself opened from an agent's terminal would otherwise hand that agent's identity on.
    /// SWITCHYARD_SOCKET stays, because the `yard` command finds Switchyard with it.
    public static func arguments(shell: String,
                                 inherited: [String: String] = ProcessInfo.processInfo.environment) -> [String] {
        let names = inherited.keys
            .filter { $0.hasPrefix("SWITCHYARD_") && $0 != "SWITCHYARD_SOCKET" }
            .sorted()
        if names.isEmpty { return [shell, "-l"] }
        var command = ["/usr/bin/env"]
        for name in names { command += ["-u", name] }
        return command + [shell, "-l"]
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
