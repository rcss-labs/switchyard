import SwiftUI
import SwitchyardKit

// An agent that seems to go in circles (design 25). Nothing here stops or changes the agent: only Send reaches it.

/// Words for a working agent: what the owner writes, or approves, and sends.
struct TellField: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let key: String
    var prefill = ""
    var placeholder = "What should the agent do?"

    var body: some View {
        let tells = store.tells
        let words = tells.text(key, prefill: prefill)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 8) {
                TextField(placeholder, text: Binding(get: { tells.text(key, prefill: prefill) }, set: { tells.set($0, for: key, prefill: prefill) }), axis: .vertical)
                    .textFieldStyle(.roundedBorder).lineLimit(1...5).labelsHidden().followingDirection(of: words)
                    .accessibilityLabel("Words for the agent")
                Button(tells.isSending(key) ? "Sending…" : "Send") { Task { await tells.send(to: session.id, key: key, prefill: prefill) } }
                    .buttonStyle(SignalButtonStyle())
                    .disabled(tells.isSending(key) || words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.connection != .connected)
            }
            if let problem = tells.problem(key) {
                Label { Text(verbatim: problem) } icon: { Image(systemName: "exclamationmark.circle") }
                    .font(.caption).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled)
            } else if tells.wasSent(key) {
                Label("Sent. The agent takes it after what it does now.", systemImage: "checkmark").font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

struct CirclesBar: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var telling = false
    @State private var showTries = false

    private var key: String { "circles:\(session.id)" }

    var body: some View {
        if let circles = store.shownCircles(session) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(ItemTone.attention.ink)
                    TimelineView(.everyMinute) { time in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(circles.headline(now: time.date)).font(.callout.weight(.semibold))
                            Text(circles.sentence(now: time.date)).font(.callout).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .help("A sign, not a verdict: a test run often on purpose, a long build, reading without edits or work outside this folder look the same.")
                    Spacer(minLength: 8)
                    if !(telling || store.tells.text(key) != "") { Button("Tell it something") { telling = true }.buttonStyle(QuietButtonStyle()) }
                    if circles.kind == .sameError { Button("Show the tries") { showTries = true }.buttonStyle(QuietButtonStyle()) }
                    Button("It is fine") { Task { await store.setCirclesQuiet(session.id, true) } }.buttonStyle(QuietButtonStyle())
                        .help("No bar and no notice for this agent. Its menu has \"Watch for circles again\".")
                }
                if let sample = circles.sample {
                    Text(verbatim: sample).font(.caption.monospaced()).lineLimit(2).textSelection(.enabled)
                        .padding(.horizontal, 8).padding(.vertical, 4)
                        .background(RoundedRectangle(cornerRadius: 5).fill(Color.primary.opacity(0.06)))
                }
                if telling || store.tells.text(key) != "" || store.tells.wasSent(key) { TellField(session: session, key: key) }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.yellow.opacity(0.13))
            .overlay(alignment: .leading) { Rectangle().fill(Color.yellow).frame(width: 3) }
            .sheet(isPresented: $showTries) { TriesSheet(session: session) }
        }
    }
}

struct TriesSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let session: Session
    @State private var tries: [CircleTry]?
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("The tries").font(.title3.weight(.semibold))
            if let problem { Text(verbatim: problem).font(.callout).foregroundStyle(.secondary) }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(Array((tries ?? []).enumerated()), id: \.offset) { row($0.element) }
                    if tries?.isEmpty == true { Text("Core has no tries of this agent any more.").foregroundStyle(.secondary) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack { Spacer(); Button("Close") { dismiss() }.keyboardShortcut(.cancelAction) }
        }
        .padding(18)
        .frame(width: 620, height: 460)
        // Read again when another try was made; an answer that is late for that is left.
        .task(id: store.session(session.id)?.circles) {
            do {
                let read = try await store.client.circleTries(session.id)
                if !Task.isCancelled { tries = read; problem = nil }
            } catch {
                if !Task.isCancelled { problem = error.localizedDescription }
            }
        }
    }

    private func row(_ one: CircleTry) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(one.at, style: .time).monospacedDigit()
                if let changed = one.changedBefore { Text(changed ? "files changed before this try" : "no file changed before this try") }
            }
            .font(.caption).foregroundStyle(.secondary)
            Text(verbatim: "$ \(one.command)").font(.callout.monospaced()).textSelection(.enabled)
            Text(verbatim: one.error).font(.caption.monospaced()).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.04)))
    }
}
