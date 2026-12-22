import Darwin
import Foundation
import SwitchyardKit

/// What a terminal runs.
struct TerminalProgram: Equatable {
    var arguments: [String]
    /// All of it: nothing of the app's own environment is added.
    var environment: [String: String]
    var folder: String?

    /// `yard attach`, for an agent that lives in Core.
    static func attach(to agentId: String, yard: String, environment: [String: String] = ProcessInfo.processInfo.environment) -> TerminalProgram {
        var environment = environment
        environment["TERM"] = "xterm-256color"
        environment["COLORTERM"] = "truecolor"
        // An app started from the Dock has no language, and tmux then shows no character beyond ASCII.
        if ["LC_ALL", "LC_CTYPE", "LANG"].allSatisfy({ environment[$0, default: ""].isEmpty }) { environment["LANG"] = "en_US.UTF-8" }
        environment["SWITCHYARD_SOCKET"] = CoreClient.defaultSocketPath()
        return TerminalProgram(arguments: [yard, "attach", agentId], environment: environment)
    }

    /// `yard run`: this terminal runs the agent's CLI itself (docs/direct-terminal.md). `clientId` tells Core
    /// which client holds the run.
    static func run(session agentId: String, yard: String, clientId: String, takeOver: Bool = false) -> TerminalProgram {
        var program = attach(to: agentId, yard: yard)
        program.arguments = [yard, "run"] + (takeOver ? ["--take-over"] : []) + [agentId]
        program.environment["SWITCHYARD_CLIENT_ID"] = clientId
        return program
    }

    /// One line for /bin/sh, which Ghostty starts. The shell becomes the program, so it has its process id.
    /// Only names of variables are in it, never values: other users can see the arguments of a process.
    var shellCommand: String {
        // Ghostty's own additions, and the app's variables it passes on.
        let added = ["TERM_PROGRAM", "TERM_PROGRAM_VERSION", "TERMINFO", "GHOSTTY_RESOURCES_DIR", "GHOSTTY_BIN_DIR",
                     "GHOSTTY_SHELL_FEATURES", "GHOSTTY_SURFACE_ID", "XDG_DATA_DIRS", "MANPATH", "OLDPWD"]
        let names = Set(added).union(ProcessInfo.processInfo.environment.keys)
            .subtracting(environment.keys).filter { $0.wholeMatch(of: /[A-Za-z_][A-Za-z0-9_]*/) != nil }.sorted()
        let program = arguments.map { "'" + $0.replacingOccurrences(of: "'", with: "'\\''") + "'" }.joined(separator: " ")
        return "unset \(names.joined(separator: " ")); exec \(program)"
    }
}

/// The processes of one terminal: the program and what it started there.
enum TerminalProcesses {
    /// Asks the program to end as closing a terminal window does, and ends by force what is left after `limit`.
    static func end(session leader: pid_t, limit: Duration) async {
        guard leader > 1 else { return }
        let deadline = ContinuousClock.now + limit
        kill(-leader, SIGHUP)
        kill(-leader, SIGCONT)
        while !members(of: leader).isEmpty {
            // A program that has ended may leave others behind; they get the same signal once it is gone.
            if ContinuousClock.now >= deadline { break }
            if !isAlive(leader) { members(of: leader).forEach { kill($0, SIGHUP) } }
            try? await Task.sleep(for: .milliseconds(20))
        }
        for _ in 0..<50 {
            let left = members(of: leader)
            if left.isEmpty { return }
            left.forEach { kill($0, SIGKILL) }
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    static func isAlive(_ pid: pid_t) -> Bool { members(of: getsid(pid)).contains(pid) }

    /// Running processes of a session. Ended ones that nobody has collected yet do not count.
    static func members(of leader: pid_t) -> [pid_t] {
        guard leader > 1 else { return [] }
        var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_UID, Int32(getuid())], size = 0
        guard sysctl(&name, 4, nil, &size, nil, 0) == 0 else { return [] }
        var list = [kinfo_proc](repeating: kinfo_proc(), count: size / MemoryLayout<kinfo_proc>.stride + 32)
        size = list.count * MemoryLayout<kinfo_proc>.stride
        guard sysctl(&name, 4, &list, &size, nil, 0) == 0 else { return [] }
        return list.prefix(size / MemoryLayout<kinfo_proc>.stride)
            .filter { Int32($0.kp_proc.p_stat) != SZOMB && getsid($0.kp_proc.p_pid) == leader }.map(\.kp_proc.p_pid)
    }
}
