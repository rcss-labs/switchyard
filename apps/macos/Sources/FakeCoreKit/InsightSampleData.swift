import Foundation
import SwitchyardKit

/// A file of Claude Code or Codex as the fake Core keeps it.
struct FakeToolFile: Sendable {
    var file: ToolFile
    var text: String
    var revision: Int

    static let sample: [FakeToolFile] = [
        make("claude-memory", .claude, .instructions, "CLAUDE.md", "/Users/me/.claude/CLAUDE.md", "# Rules for every project\n\n## Working with me\n- Be brief. Say what you ran.\n- When a choice is not obvious, say why in a sentence.\n\n## Code\n- Write a failing test before a fix.\n- Follow the names already used in the file.\n- No new dependency without asking.\n\n## Git\n- Conventional commits: feat, fix, chore, docs.\n- Never push to main.\n"),
        make("codex-agents", .codex, .instructions, "AGENTS.md", "/Users/me/.codex/AGENTS.md", "# Rules for every project\n\n- Be brief. Say what you ran.\n- Write a failing test before a fix.\n- Never print tokens, keys or passwords.\n"),
        make("claude-agent-reviewer", .claude, .agent, "reviewer.md", "/Users/me/.claude/agents/reviewer.md", "---\nname: reviewer\ndescription: Reads a diff and reports real problems.\ntools: Read, Grep, Glob\n---\n\nReport only problems that would change the result.\n"),
        make("claude-agent-test-writer", .claude, .agent, "test-writer.md", "/Users/me/.claude/agents/test-writer.md", "---\nname: test-writer\ndescription: Writes a focused failing test.\n---\n\nCover one behaviour per test.\n"),
        make("claude-command-commit", .claude, .command, "commit.md", "/Users/me/.claude/commands/commit.md", "Write a conventional commit message for the staged changes. Say why, not only what.\n"),
        make("claude-settings", .claude, .settings, "settings.json", "/Users/me/.claude/settings.json", "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\"Bash(git status)\", \"Bash(cargo test:*)\"],\n    \"deny\": [\"Read(./.env)\"]\n  }\n}\n"),
        make("codex-config", .codex, .settings, "config.toml", "/Users/me/.codex/config.toml", "model = \"gpt-5-codex\"\napproval_policy = \"on-request\"\nsandbox_mode = \"workspace-write\"\n"),
    ]

    static func make(_ id: String, _ agent: AgentKind, _ kind: ToolFileKind, _ name: String, _ path: String, _ text: String) -> FakeToolFile {
        FakeToolFile(file: ToolFile(id: id, agent: agent, kind: kind, name: name, path: path, exists: true,
                                    modifiedAt: Date().addingTimeInterval(-86_400 * 3), size: UInt64(text.utf8.count)), text: text, revision: 1)
    }
}

extension FakeCoreState {
    // MARK: Tool files

    public func toolFileText(_ id: String) -> String? { lock.withLock { toolFiles.first { $0.file.id == id }?.text } }

    /// Another program changed the file after a client read it.
    public func changeToolFileElsewhere(_ id: String, to text: String) {
        lock.withLock {
            if let i = toolFiles.firstIndex(where: { $0.file.id == id }) { toolFiles[i].text = text; toolFiles[i].revision += 1; toolFiles[i].file.exists = true }
        }
    }

    public func addUnreadableToolFile(id: String, problem: String) {
        lock.withLock {
            toolFiles.append(FakeToolFile(file: ToolFile(id: id, agent: .claude, kind: .agent, name: "broken.md", path: "/Users/me/.claude/agents/broken.md",
                                                         exists: true, size: 2_000_000, problem: problem), text: "", revision: 1))
        }
    }

    /// The file does not exist yet (CLAUDE.md before the owner wrote one).
    public func removeToolFile(_ id: String) {
        lock.withLock {
            if let i = toolFiles.firstIndex(where: { $0.file.id == id }) { toolFiles[i].text = ""; toolFiles[i].file.exists = false; toolFiles[i].file.size = 0; toolFiles[i].file.modifiedAt = nil }
        }
    }

    private func revisionText(_ f: FakeToolFile) -> String? { f.file.exists ? "rev-\(f.revision)" : nil }

    func handleInsight(method: String, params: JSONValue, requireAdmin: () throws -> Void) throws -> JSONValue {
        func id() throws -> String {
            guard let v = params["id"]?.stringValue else { throw RPCFailure(-32602, "missing id") }
            return v
        }
        switch method {
        case "usage.history":
            var days = 30
            if case .number(let n)? = params["days"] { days = Int(n) }
            guard (1...366).contains(days) else { throw RPCFailure(-32602, "days must be 1 to 366") }
            if lock.withLock({ failWideUsage }), days > 30 { throw RPCFailure(-32603, "internal error") }
            lock.withLock { lastUsageDays = days; usageRequests.append(days) }
            return try JSONValue(encoding: usageHistory(days: days))
        case "machine.status":
            let period = params["period"]?.stringValue.flatMap(MachinePeriod.init(rawValue:)) ?? .hour
            let scenario: MachineScenario = lock.withLock { machineStatusCalls += 1; lastMachinePeriod = period; return machineScenario }
            return try JSONValue(encoding: machineStatus(period: period, scenario: scenario))
        case "tool_files.list":
            return try JSONValue(encoding: lock.withLock { toolFiles.map(\.file) })
        case "tool_files.read":
            let wanted = try id()
            let found = lock.withLock { toolFiles.first { $0.file.id == wanted } }
            guard let f = found else { throw RPCFailure(CoreError.notFoundCode, "no such file") }
            if let problem = f.file.problem { throw RPCFailure(-32602, problem) }
            return try JSONValue(encoding: ToolFileContent(file: f.file, content: f.text, revision: revisionText(f)))
        default: // tool_files.save
            try requireAdmin()
            let wanted = try id()
            guard let content = params["content"]?.stringValue else { throw RPCFailure(-32602, "missing content") }
            let sent = params["revision"]?.stringValue
            return try JSONValue(encoding: try lock.withLock {
                guard let i = toolFiles.firstIndex(where: { $0.file.id == wanted }) else { throw RPCFailure(CoreError.notFoundCode, "no such file") }
                if let problem = toolFiles[i].file.problem { throw RPCFailure(-32602, problem) }
                guard sent == revisionText(toolFiles[i]) else { throw RPCFailure(CoreError.conflictCode, "\(toolFiles[i].file.name) changed on disk after it was read.") }
                let name = toolFiles[i].file.name
                if name.hasSuffix(".json"), (try? JSONSerialization.jsonObject(with: Data(content.utf8))) == nil {
                    throw RPCFailure(-32602, "\(name) is not valid JSON (line 1). Nothing was saved.")
                }
                toolFiles[i].text = content; toolFiles[i].revision += 1
                toolFiles[i].file.exists = true; toolFiles[i].file.size = UInt64(content.utf8.count); toolFiles[i].file.modifiedAt = Date()
                return ToolFileContent(file: toolFiles[i].file, content: content, revision: revisionText(toolFiles[i]))
            })
        }
    }

    // MARK: Usage history

    private struct UsageSample {
        let id: String, name: String, agent: AgentKind, repo: String?, model: String, state: SessionState?
        let start: Int, days: Int, cost: Double, tokensMillions: Double, worked: Double, waited: Double, allowed: UInt32, denied: UInt32, pr: Bool
    }
    private static let usageSamples: [UsageSample] = [
        .init(id: "s1", name: "Move dev Mongo to DocumentDB", agent: .claude, repo: "infra", model: "claude-opus-5-5", state: .waitingOnMe, start: 6, days: 7, cost: 31.63, tokensMillions: 6.2, worked: 16, waited: 4.0, allowed: 9, denied: 1, pr: true),
        .init(id: "s5", name: "Tag untagged EBS volumes", agent: .claude, repo: "infra", model: "claude-opus-5-5", state: .review, start: 12, days: 6, cost: 24.84, tokensMillions: 4.9, worked: 11, waited: 11.2, allowed: 7, denied: 0, pr: true),
        .init(id: "s6", name: "Upgrade EKS add-ons", agent: .codex, repo: "infra", model: "gpt-5-codex", state: .done, start: 20, days: 8, cost: 21.02, tokensMillions: 5.1, worked: 19, waited: 2.8, allowed: 12, denied: 1, pr: true),
        .init(id: "s3", name: "Review retry logic", agent: .claude, repo: "infra", model: "claude-sonnet-5-5", state: .running, start: 3, days: 4, cost: 16.75, tokensMillions: 4.4, worked: 8, waited: 0.8, allowed: 5, denied: 0, pr: false),
        .init(id: "s2", name: "Rotate Jenkins agent certificates", agent: .codex, repo: "ci-tools", model: "gpt-5-codex", state: .waitingOnMe, start: 8, days: 9, cost: 14.20, tokensMillions: 3.6, worked: 13, waited: 9.6, allowed: 6, denied: 1, pr: false),
        .init(id: "s7", name: "Fix flaky Terraform lint job", agent: .claude, repo: "ci-tools", model: "claude-sonnet-5-5", state: .failed, start: 26, days: 5, cost: 7.50, tokensMillions: 2.0, worked: 5.6, waited: 2.0, allowed: 3, denied: 2, pr: false),
        .init(id: "s4", name: "Try out a Rust CLI idea", agent: .claude, repo: nil, model: "claude-haiku-5-5", state: .running, start: 1, days: 2, cost: 1.06, tokensMillions: 0.9, worked: 2.4, waited: 0.6, allowed: 2, denied: 0, pr: false),
        .init(id: "h3", name: "Alerts for the staging cluster", agent: .claude, repo: "infra", model: "claude-sonnet-5-5", state: .done, start: 36, days: 6, cost: 22.30, tokensMillions: 5.6, worked: 10, waited: 1.9, allowed: 8, denied: 0, pr: true),
        .init(id: "h4", name: "Clean up unused IAM roles", agent: .claude, repo: "infra", model: "claude-opus-5-5", state: .done, start: 47, days: 9, cost: 33.70, tokensMillions: 6.4, worked: 14, waited: 3.3, allowed: 11, denied: 3, pr: true),
        .init(id: "h1", name: "Move CI cache to S3", agent: .codex, repo: "ci-tools", model: "gpt-5-codex", state: .done, start: 58, days: 14, cost: 28.40, tokensMillions: 6.8, worked: 22, waited: 6.1, allowed: 14, denied: 1, pr: true),
        .init(id: "h2", name: "Split the network module", agent: .claude, repo: "infra", model: "claude-opus-5-5", state: .done, start: 80, days: 17, cost: 41.10, tokensMillions: 8.3, worked: 27, waited: 5.2, allowed: 19, denied: 2, pr: true),
    ]

    /// The helper model an agent also used, and its share of the tokens and of the cost.
    private static let secondModel: [String: (String, Double, Double)] = [
        "s1": ("claude-haiku-5-5", 0.22, 0.05), "s5": ("claude-sonnet-5-5", 0.35, 0.24), "s3": ("claude-haiku-5-5", 0.30, 0.09),
        "h2": ("claude-sonnet-5-5", 0.30, 0.20), "h4": ("claude-haiku-5-5", 0.25, 0.06),
    ]
    private static func usage(_ r: UsageSample, model: String, tokens: Double, cost: Double, day: Int) -> TokenUsage {
        // How much is read from the cache differs by model and a little by day.
        let reuse: Double = (model.contains("opus") ? 9.5 : model.contains("sonnet") ? 7.0 : model.contains("haiku") ? 3.2 : 5.0) * (0.85 + 0.3 * abs(sin(Double(day * 3 + r.start))))
        var u = TokenUsage()
        u.inputTokens = UInt64(tokens * 0.8); u.outputTokens = UInt64(tokens * 0.2)
        u.cacheReadTokens = UInt64(tokens * 0.8 * reuse)
        u.cacheWriteTokens = r.agent == .claude ? UInt64(tokens * 0.8 * 0.9) : 0
        u.estimatedCostUsd = cost
        return u
    }

    private static func extraUsage(_ n: Int) -> [UsageSample] {
        let repos: [String?] = ["infra", "ci-tools", nil, "web-app", "docs"]
        let states: [SessionState?] = [.running, .done, .review, .failed, .waitingOnMe, nil]
        let models = ["claude-opus-5-5", "claude-sonnet-5-5", "gpt-5-codex"]
        // Spelled out with types: Swift 6.3 gives up on it as one expression.
        return (0..<n).map { (i: Int) -> UsageSample in
            let agent: AgentKind = i % 3 == 2 ? .codex : .claude
            let cost: Double = 1 + Double(i % 9) * 1.7
            let tokens: Double = 0.4 + Double(i % 5) * 0.3
            let worked: Double = 1 + Double(i % 6)
            let waited: Double = Double(i % 4) * 0.7
            return UsageSample(id: "x\(i)", name: "Extra agent \(i + 1)", agent: agent, repo: repos[i % repos.count], model: models[i % models.count],
                               state: states[i % states.count], start: i % 28, days: 3, cost: cost, tokensMillions: tokens,
                               worked: worked, waited: waited, allowed: UInt32(i % 5), denied: UInt32(i % 2), pr: i % 3 == 0)
        }
    }

    private func usageHistory(days: Int) -> UsageHistory {
        let calendar = Calendar.current
        let today = calendar.startOfDay(for: Date())
        func dayBack(_ n: Int) -> CalendarDay { CalendarDay(date: calendar.date(byAdding: .day, value: -n, to: today) ?? today, calendar: calendar) }
        var entries: [UsageEntry] = []
        var sessions: [UsageSession] = []
        for r in (Self.usageSamples + Self.extraUsage(extraInsightSessions)) where usageSampleEnabled {
            let weights = (0..<r.days).map { 1 + sin(Double($0 * 7 + r.start)) * 0.7 }
            let total = weights.reduce(0, +)
            var inPeriod = 0
            var share = 0.0
            for (i, w) in weights.enumerated() where r.start - i >= 0 && r.start - i < days {
                let f = w / total
                let (other, tokenShare, costShare) = Self.secondModel[r.id] ?? ("", 0, 0)
                let tokens = r.tokensMillions * 1e6 * f, cost = r.cost * f
                entries.append(UsageEntry(day: dayBack(r.start - i), sessionId: r.id, model: r.model, usage: Self.usage(r, model: r.model, tokens: tokens * (1 - tokenShare), cost: cost * (1 - costShare), day: i)))
                if tokenShare > 0 { entries.append(UsageEntry(day: dayBack(r.start - i), sessionId: r.id, model: other, usage: Self.usage(r, model: other, tokens: tokens * tokenShare, cost: cost * costShare, day: i + 5))) }
                inPeriod += 1; share += f
            }
            guard inPeriod > 0 else { continue }
            let hours = { (h: Double) -> UInt64 in UInt64(h * 3600 * share) }
            sessions.append(UsageSession(id: r.id, name: r.name, agent: r.agent, repo: r.repo, state: r.state,
                                         createdAt: Date().addingTimeInterval(-Double(r.start) * 86_400), endedAt: nil,
                                         workedSeconds: hours(r.worked), waitedSeconds: hours(r.waited),
                                         approvalsAllowed: r.allowed, approvalsDenied: r.denied, pullRequest: r.pr))
        }
        return UsageHistory(from: dayBack(days - 1), to: dayBack(0), timesSince: Date().addingTimeInterval(-86_400 * 90), entries: entries, sessions: sessions)
    }

    // MARK: Machine

    private struct MachineSample {
        let id: String, cpu: Double, memoryGB: Double, disk: Double, network: Double, folderGB: Double, processes: [(String, UInt32, Double, Double)], count: UInt32
    }
    private static let machineSamples: [MachineSample] = [
        .init(id: "s3", cpu: 27, memoryGB: 6.8, disk: 14, network: 1.2, folderGB: 1.9, processes: [("cargo test", 2, 17, 2.4), ("rustc", 3, 6, 3.1), ("claude", 1, 3, 1.0), ("git", 1, 1, 0.1)], count: 9),
        .init(id: "s4", cpu: 6, memoryGB: 1.8, disk: 3, network: 0.4, folderGB: 1.4, processes: [("cargo check", 1, 4, 0.8), ("claude", 1, 2, 1.0)], count: 5),
        .init(id: "s1", cpu: 1, memoryGB: 3.9, disk: 0, network: 0, folderGB: 4.2, processes: [("terraform-ls", 1, 1, 2.9), ("claude", 1, 0, 1.0)], count: 9),
        .init(id: "s2", cpu: 0, memoryGB: 0.5, disk: 0, network: 0, folderGB: 0.3, processes: [("codex", 1, 0, 0.5)], count: 3),
    ]
    private static let gib = 1_073_741_824.0
    private static func extraMachine(_ n: Int) -> [MachineSample] {
        (0..<n).map { (i: Int) -> MachineSample in
            let cpu: Double = Double(i % 7) * 0.4
            let memory: Double = 0.3 + Double(i % 5) * 0.4
            let network: Double = Double(i % 4) * 0.1
            let folder: Double = 0.2 + Double(i % 9) * 0.3
            return MachineSample(id: "x\(i)", cpu: cpu, memoryGB: memory, disk: Double(i % 3), network: network, folderGB: folder,
                                 processes: [("claude", 1, 0.2, 0.6)], count: 3 + UInt32(i % 4))
        }
    }

    /// A believable history ending at `now`: slow drift with short bursts of work, the same for the same seed.
    private static func wave(_ seed: String, now: Double, steady: Bool, coarse: Int, samples: Int) -> [Double] {
        var state = UInt64(seed.unicodeScalars.reduce(7) { $0 &* 31 &+ Int($1.value) } &+ coarse &* 977)
        func random() -> Double { state = state &* 6364136223846793005 &+ 1442695040888963407; return Double(state >> 40) / Double(1 << 24) }
        var level = steady ? 0.85 : 0.7, burst = 0
        var out: [Double] = []
        for _ in 0..<coarse {
            level = steady ? min(1.02, max(0.8, level + (random() - 0.44) * 0.02)) : min(1.15, max(0.35, level + (random() - 0.5) * 0.22))
            if burst > 0 { burst -= 1 } else if !steady, random() > 0.93 { burst = 2 + Int(random() * 4) }
            out.append(now * (burst > 0 ? level * 1.7 : level))
        }
        let blend = steady ? 20 : 4
        for k in 0..<min(blend, coarse) { let w = Double(k) / Double(blend); out[coarse - 1 - k] = now * (1 - w) + out[coarse - 1 - k] * w }
        return (0..<samples).map { i in
            let x = Double(i) / Double(max(1, samples - 1)) * Double(coarse - 1)
            let lo = Int(x), hi = min(coarse - 1, lo + 1), f = x - Double(lo)
            return out[lo] * (1 - f) + out[hi] * f
        }
    }

    private func machineStatus(period: MachinePeriod, scenario: MachineScenario) -> MachineStatus {
        let now = Date()
        let startOfDay = Calendar.current.startOfDay(for: now)
        if scenario == .justStarted {
            return MachineStatus(cores: 12, memoryTotalBytes: UInt64(36 * Self.gib), diskFreeBytes: 212_000_000_000, intervalSeconds: 10, history: [], sessions: [], today: nil)
        }
        let step: TimeInterval = period == .hour ? 10 : 60
        var samples = period == .hour ? 360 : 1440
        if scenario == .sparse { samples = 60 }
        let coarse = scenario == .sparse ? 30 : 90
        func series(_ id: String, _ value: Double, _ steady: Bool, _ tag: String) -> [Double] {
            Self.wave(id + tag + period.rawValue, now: value, steady: steady, coarse: coarse, samples: samples)
        }
        var per: [String: [[Double]]] = [:]   // id -> cpu, memory, disk, network
        let allSamples = Self.machineSamples + Self.extraMachine(extraInsightSessions)
        for m in allSamples {
            per[m.id] = [series(m.id, m.cpu, false, "c"), series(m.id, m.memoryGB * Self.gib, true, "m"), series(m.id, m.disk * 1e6, false, "d"), series(m.id, m.network * 1e6, false, "n")]
        }
        let rest = [series("rest", 13, false, "c"), series("rest", 11.5 * Self.gib, true, "m"), series("rest", 4e6, false, "d"), series("rest", 0.8e6, false, "n")]
        var history: [MachinePoint] = []
        for k in 0..<samples {
            if scenario == .sparse, (28..<40).contains(k) { continue }   // Core was asleep
            var sessions: [String: Load] = [:]
            var sums = [0.0, 0.0, 0.0, 0.0]
            for m in allSamples {
                let v = per[m.id]!
                var load = Load(cpuPercent: v[0][k], memoryBytes: UInt64(v[1][k]), diskBytesPerSecond: v[2][k], networkBytesPerSecond: v[3][k])
                if scenario == .sparse {
                    if m.id == "s3", k < 20 { load.diskBytesPerSecond = nil }
                    load.networkBytesPerSecond = nil   // nettop is not allowed to run
                }
                sessions[m.id] = load
                for j in 0..<4 { sums[j] += v[j][k] }
            }
            let total = Load(cpuPercent: min(100, sums[0] + rest[0][k]), memoryBytes: UInt64(sums[1] + rest[1][k]),
                             diskBytesPerSecond: sums[2] + rest[2][k], networkBytesPerSecond: scenario == .sparse ? nil : sums[3] + rest[3][k])
            history.append(MachinePoint(at: now.addingTimeInterval(-Double(samples - 1 - k) * step), total: total, sessions: sessions))
        }
        let details = allSamples.map { m in
            MachineSession(sessionId: m.id, processes: m.processes.map { ProcessGroup(name: $0.0, count: $0.1, cpuPercent: $0.2, memoryBytes: UInt64($0.3 * Self.gib)) },
                           processCount: m.count, folderBytes: scenario == .sparse && m.id == "s1" ? nil : UInt64(m.folderGB * 1e9))
        }
        let today = MachineDay(since: startOfDay, busiestAt: now.addingTimeInterval(-3 * 3600), busiestCpuPercent: 88, peakMemoryBytes: UInt64(29.6 * Self.gib),
                               agentsWrittenBytes: scenario == .sparse ? nil : 61_000_000_000)
        return MachineStatus(cores: 12, memoryTotalBytes: UInt64(36 * Self.gib), diskFreeBytes: 212_000_000_000, intervalSeconds: 10,
                             history: history, sessions: details, today: today, docker: dockerStatus(samples: samples, step: step, now: now))
    }
}
