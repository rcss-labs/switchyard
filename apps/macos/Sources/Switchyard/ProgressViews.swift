import SwiftUI
import SwitchyardKit

// How far each agent is (docs/superpowers/specs/2026-12-23-progress-ready-teach-files-design.md, 24).

private struct ProgressBar: View {
    let progress: RunProgress
    var body: some View {
        if let count = progress.count {
            HStack(spacing: 6) {
                GeometryReader { area in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.primary.opacity(0.1))
                        Capsule().fill(Brand.signalOrange).frame(width: area.size.width * progress.fraction)
                    }
                }
                .frame(height: 3)
                Text(count).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(count) steps done")
        }
    }
}

/// For how long the agent works on the present message.
struct WorkingTime: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let progress = store.progress(of: session.id).now
        if session.state == .running, progress?.workingSince != nil {
            TimelineView(.everyMinute) { time in
                Text(progress?.elapsed(now: time.date) ?? "").font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            }
        }
    }
}

/// What a running agent does now, and how far its list is. Under the name, in the list of agents.
struct RowProgress: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let progress = store.progress(of: session.id).now
        if let progress, session.state == .running || (session.state == .waitingOnMe && !session.isFinishedTurn) {
            VStack(alignment: .leading, spacing: 2) {
                // One that waits shows its question in the line above instead.
                if session.state == .running, let line = progress.line {
                    Text(verbatim: line).font(.caption2).lineLimit(1).help(line)
                }
                ProgressBar(progress: progress)
            }
        }
    }
}

/// The first card of the agent's Info panel: its steps, and those of its subagents.
struct StepsCard: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let box = store.progress(of: session.id)
        let lists = box.lists.filter { !$0.steps.isEmpty }
        let active = session.state == .running || session.state == .waitingOnMe
        Group {
            if store.progressSupported, active, box.now != nil || !lists.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Text("Steps").font(.headline)
                        Spacer()
                        WorkingTime(session: session)
                    }
                    if let line = session.state == .waitingOnMe ? AgentAsk.words(for: session) : box.now?.line {
                        Text(verbatim: line).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let now = box.now { ProgressBar(progress: now) }
                    ForEach(lists) { StepList(list: $0, total: box.now?.total ?? 0) }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
            }
        }
        // Read again when the agent reports something new.
        .task(id: box.now) { await store.readSteps(of: session.id) }
    }
}

private struct StepList: View {
    let list: ProgressList
    let total: Int
    @State private var unfolded = false

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 5) {
            if let heading = list.heading { Text(verbatim: heading).font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            ForEach(list.rows(unfolded: unfolded)) { row in
                switch row {
                case .folded(let count):
                    Button { unfolded = true } label: {
                        Label("\(count) done", systemImage: "chevron.right").font(.callout)
                    }
                    .buttonStyle(.plain).foregroundStyle(.secondary)
                case .step(_, let step):
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        mark(step.state).frame(width: 14)
                        Text(verbatim: step.text).font(.callout.weight(step.state == .inProgress ? .semibold : .regular))
                            .foregroundStyle(step.state == .done ? .secondary : .primary)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if list.more(total: total) > 0 { Text("…and \(list.more(total: total)) more").font(.caption).foregroundStyle(.secondary) }
        }
    }

    private func mark(_ state: StepState) -> some View {
        let (symbol, name): (String, String) = switch state {
        case .done: ("checkmark.circle.fill", "Done")
        case .inProgress: ("circle.inset.filled", "Now")
        case .pending: ("circle", "Next")
        }
        return Image(systemName: symbol).font(.system(size: 11))
            .foregroundStyle(state == .inProgress ? Brand.orangeText : Color.secondary)
            .accessibilityLabel(name)
    }
}
