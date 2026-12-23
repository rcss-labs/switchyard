import SwiftUI
import SwitchyardKit

// The limits of the plans (design 40). A figure that no tool told is said to be unknown, never guessed.

private func toolName(_ tool: ToolLimits) -> String { tool.agent.label + (tool.host.map { " on \($0)" } ?? "") }

/// The rows and the owner's two switches: on the Usage screen and behind "Limits" at the foot of the sidebar.
struct LimitsCard: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if store.limits.supported, let limits = store.limits.limits {
            TimelineView(.everyMinute) { time in
                VStack(alignment: .leading, spacing: 12) {
                    ForEach(Array(limits.tools.enumerated()), id: \.offset) { tool($0.element, now: time.date) }
                    if limits.tools.isEmpty { Text("Nothing is known yet: no tool told a limit.").font(.callout).foregroundStyle(.secondary) }
                    Divider()
                    LimitSwitch(title: "Continue by itself when the limit resets", value: store.settings.continueAfterLimit, path: \.continueAfterLimit)
                    Text(limits.waitingLine(now: time.date, on: store.settings.continueAfterLimit == true)).font(.caption).foregroundStyle(.secondary)
                    Text("Nothing is typed into a terminal you typed in since the agent's last message; you are told that it waits.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if limits.tools.contains(where: { $0.continuesItself == true }) {
                        Text("Claude Code continues by itself. Switchyard types only when it does not.").font(.caption).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    LimitSwitch(title: "Suggest the tool with more left for new agents", value: store.settings.suggestAgentByLimits, path: \.suggestAgentByLimits)
                    if let suggested = limits.suggestedAgent { Text("now: \(suggested.label)").font(.caption).foregroundStyle(.secondary) }
                }
            }
        }
    }

    @ViewBuilder private func tool(_ tool: ToolLimits, now: Date) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(tool.windows.enumerated()), id: \.offset) { window($0.element, of: tool, now: now) }
            if !tool.windows.contains(where: { $0.usedPercent != nil || $0.resetsAt != nil }) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(toolName(tool)).font(.callout.weight(.semibold))
                    Text("\(tool.agent.label) does not tell how much is left").font(.caption).foregroundStyle(.secondary)
                }
            }
            if let problem = tool.problem { Text(verbatim: problem).font(.caption).foregroundStyle(ItemTone.attention.ink).textSelection(.enabled) }
            if let credits = tool.credits { Text("Credits left: \(credits ? "yes" : "no")").font(.caption).foregroundStyle(.secondary) }
        }
    }

    private func window(_ window: LimitWindow, of tool: ToolLimits, now: Date) -> some View {
        let used = window.used(now: now)
        let color: Color = window.reached ? .red : window.outlook == .fullBeforeReset || (used ?? 0) >= 90 ? Brand.signalOrange : .accentColor
        return VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: "\(toolName(tool)), \(window.length)").font(.callout.weight(.semibold))
                Spacer(minLength: 8)
                if let used { Text("\(Int(used.rounded()))%").font(.callout.monospacedDigit().weight(.semibold)) }
            }
            // No figure, no bar.
            if let used {
                GeometryReader { area in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.primary.opacity(0.1))
                        Capsule().fill(color).frame(width: area.size.width * min(max(used / 100, 0), 1))
                    }
                }
                .frame(height: 5)
                .accessibilityHidden(true)
            }
            Text([window.line(now: now), window.age(now: now)].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// A switch of Core's settings that is saved at once. It shows what is stored, and waits while it is saved.
private struct LimitSwitch: View {
    @Environment(AppStore.self) private var store
    let title: String
    let value: Bool?
    let path: WritableKeyPath<CoreSettings, Bool?>
    @State private var saving: Bool?

    var body: some View {
        if value != nil {
            Toggle(title, isOn: Binding(get: { saving ?? value ?? false }, set: { new in
                saving = new
                Task { await store.setLimitSwitch(path, new); saving = nil }
            }))
            .toggleStyle(.switch).controlSize(.small).font(.callout)
            .disabled(saving != nil || store.connection != .connected)
        }
    }
}

/// "Limits" at the foot of the sidebar: the fullest window of each tool; the card opens from it.
struct LimitsFooter: View {
    @Environment(AppStore.self) private var store
    @State private var open = false

    var body: some View {
        if store.limits.supported, let limits = store.limits.limits, !limits.tools.isEmpty {
            Button { open = true } label: {
                TimelineView(.everyMinute) { time in
                    HStack(spacing: 6) {
                        Image(systemName: "gauge.with.needle")
                        Text("Limits")
                        Spacer(minLength: 4)
                        Text(verbatim: summary(limits, now: time.date)).monospacedDigit().lineLimit(1)
                    }
                    .font(.caption).foregroundStyle(.secondary).contentShape(Rectangle())
                }
            }
            .buttonStyle(.plain)
            .popover(isPresented: $open, arrowEdge: .trailing) { LimitsCard().padding(14).frame(width: 340) }
        }
    }

    private func summary(_ limits: Limits, now: Date) -> String {
        // A login that told nothing stands in the card, not in this line.
        let told = limits.tools.filter { tool in tool.windows.contains { $0.reached || $0.used(now: now) != nil } }
        return (told.isEmpty ? limits.tools : told).map { tool in
            let name = (tool.agent == .claude ? "Claude" : "Codex") + (tool.host.map { " (\($0))" } ?? "")
            if tool.windows.contains(where: \.reached) { return "\(name) full" }
            let most = tool.windows.compactMap { $0.used(now: now) }.max()
            return most.map { "\(name) \(Int($0.rounded()))%" } ?? "\(name) ?"
        }.joined(separator: " · ")
    }
}
