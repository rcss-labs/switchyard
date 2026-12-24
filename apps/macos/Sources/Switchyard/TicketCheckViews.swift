import AppKit
import SwiftUI
import SwitchyardKit

/// "Ready for an agent?" of an opened item (design 27). It says what is there and what is missing and offers the
/// question; it stops nothing.
struct TicketCheckCard: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    /// "Start anyway": the same as "Send to agent".
    let start: () -> Void

    private var checks: TicketChecks { store.ticketChecks }

    var body: some View {
        if checks.isShown(for: item), checks.check(item.id) != nil || checks.problem(item.id) != nil {
            VStack(alignment: .leading, spacing: 9) {
                header
                if let check = checks.check(item.id) {
                    if check.state == .failed, let problem = check.problem { note(problem, "exclamationmark.triangle") }
                    if check.state == .ready {
                        ForEach(Array(check.found.enumerated()), id: \.offset) { line($0.element, found: true) }
                        ForEach(Array(check.missing.enumerated()), id: \.offset) { line($0.element, found: false) }
                        if !check.missing.isEmpty { question(check) }
                    }
                }
                if let problem = checks.problem(item.id) { note(problem, "exclamationmark.circle") }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
        }
    }

    private var header: some View {
        let check = checks.check(item.id)
        return HStack(spacing: 8) {
            Text("Ready for an agent?").font(.headline).accessibilityAddTraits(.isHeader)
            if let check {
                if check.state == .working { ProgressView().controlSize(.small).scaleEffect(0.7).frame(width: 14, height: 14) }
                let ready = check.state == .ready && check.missing.isEmpty
                ToneChip(chip: ItemChip(check.headline, ready ? .good : check.state == .ready ? .attention : .neutral))
            }
            Spacer(minLength: 8)
            if check?.state != .working {
                Button("Check again") { Task { await checks.load(item.id, refresh: true) } }
                    .buttonStyle(.link).font(.callout).disabled(store.connection != .connected)
            }
        }
    }

    private func line(_ text: String, found: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: found ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(found ? ItemTone.good.ink : ItemTone.attention.ink)
                .accessibilityLabel(found ? "There" : "Missing")
            Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true).followingDirection(of: text)
        }
        .font(.callout)
    }

    private func note(_ text: String, _ symbol: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol)
            Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        .font(.callout).foregroundStyle(.secondary)
    }

    @ViewBuilder private func question(_ check: TicketCheck) -> some View {
        let text = checks.question(item.id)
        VStack(alignment: .leading, spacing: 8) {
            if let asked = check.askedAt {
                Label("Asked on \(asked.formatted(date: .abbreviated, time: .shortened))", systemImage: "paperplane")
                    .font(.callout).foregroundStyle(.secondary)
            } else if !text.isEmpty || check.question != nil {
                Text(verbatim: "Question for \(check.ask?.whom ?? "the reporter")").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                if check.ask?.action != nil {
                    TextEditor(text: Binding(get: { checks.question(item.id) }, set: { checks.setQuestion($0, for: item.id) }))
                        .font(.body).scrollContentBackground(.hidden).scrollIndicators(.never)
                        .frame(minHeight: 40, maxHeight: 140).fixedSize(horizontal: false, vertical: true)
                        .followingDirection(of: text)
                        .padding(6)
                        .background(RoundedRectangle(cornerRadius: 8).fill(Color(nsColor: .textBackgroundColor)))
                        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Brand.fieldEdge))
                        .accessibilityLabel("Question")
                } else {
                    Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    if let reason = check.ask?.blocked { note(reason, "lock") }
                }
            }
            HStack {
                Spacer()
                if check.askedAt == nil, check.ask?.action == nil, !text.isEmpty {
                    Button("Copy question") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(text, forType: .string) }
                        .buttonStyle(QuietButtonStyle())
                }
                Button("Start anyway", action: start).buttonStyle(QuietButtonStyle())
                if check.askedAt == nil, check.ask?.action != nil {
                    Button(checks.isSending(item.id) ? "Asking…" : item.source == .slack ? "Ask in the thread" : "Ask in the ticket") {
                        Task { await checks.ask(item.id) }
                    }
                    .buttonStyle(SignalButtonStyle())
                    .disabled(!checks.canAsk(item.id) || store.connection != .connected)
                }
            }
        }
        .padding(.top, 2)
    }
}
