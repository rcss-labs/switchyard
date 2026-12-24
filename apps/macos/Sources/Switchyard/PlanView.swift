import SwiftUI
import SwitchyardKit

// The plan screen (docs/api.md, "Plan"): the status report that nobody has to ask for. Every title, note and
// reason is an agent's or the owner's text and is shown as typed.

/// An agent's text on one line, as typed: never markup.
private func plain(_ text: String) -> String { text.split(whereSeparator: \.isNewline).joined(separator: " ") }

private func color(_ state: PlanState) -> Color {
    switch state {
    case .done: .green
    case .running: Brand.signalOrange
    case .waiting: .yellow
    case .failed: .red
    case .todo, .skipped: .secondary
    }
}

/// Filled when something happened, a ring while it is open: the state does not hang on the colour alone.
private struct StateMark: View {
    let state: PlanState
    var body: some View {
        Group {
            switch state {
            case .done, .running: Circle().fill(color(state))
            case .failed: Image(systemName: "xmark.circle.fill").resizable().foregroundStyle(color(state))
            case .waiting: Circle().strokeBorder(color(state), lineWidth: 2.5)
            case .todo, .skipped: Circle().strokeBorder(Color.secondary, lineWidth: 1)
            }
        }
        .frame(width: 9, height: 9)
        .accessibilityHidden(true)
    }
}

/// What the small sheet of a name is for.
private enum Naming: Identifiable {
    case group
    case goal(group: String)
    case rename(id: String, title: String)

    var id: String {
        switch self {
        case .group: "group"
        case .goal(let group): "goal:\(group)"
        case .rename(let id, _): "rename:\(id)"
        }
    }
    var title: String {
        switch self {
        case .group: "New group"
        case .goal: "New goal"
        case .rename: "Rename"
        }
    }
    func edit(_ text: String) -> PlanEdit {
        switch self {
        case .group: .addGroup(title: text)
        case .goal(let group): .addGoal(group: group, title: text)
        case .rename(let id, _): .rename(id: id, title: text)
        }
    }
}

struct PlanView: View {
    @Environment(AppStore.self) private var store
    @State private var naming: Naming?
    @State private var name = ""

    var body: some View {
        Group {
            if let plan = store.plan.plan {
                GeometryReader { area in
                    TimelineView(.everyMinute) { time in board(plan, now: time.date, wide: area.size.width >= 820) }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle("Plan")
        .onAppear { store.plan.entered() }
        .onDisappear { store.plan.left() }
        // What keeps Core reading the subagents of all agents, while the screen can be seen.
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(10))
                if !Task.isCancelled, NSApp.occlusionState.contains(.visible) { await store.plan.load() }
            }
        }
        .alert(naming?.title ?? "", isPresented: Binding(get: { naming != nil }, set: { if !$0 { naming = nil } })) {
            TextField("Name", text: $name)
            Button("Save") {
                let text = name.trimmingCharacters(in: .whitespacesAndNewlines)
                if let naming, !text.isEmpty { Task { await store.plan.edit(naming.edit(text)) } }
                naming = nil
            }
            Button("Cancel", role: .cancel) { naming = nil }
        }
    }

    private func ask(_ naming: Naming) {
        if case .rename(_, let title) = naming { name = title } else { name = "" }
        self.naming = naming
    }

    private func board(_ plan: Plan, now: Date, wide: Bool) -> some View {
        let model = store.plan
        let layout = plan.layout(showFinished: model.showFinished, showHidden: model.showHidden, open: model.open, earlier: model.earlier)
        return VStack(alignment: .leading, spacing: 10) {
            head(plan)
            tiles(plan.counts)
            since(plan, now: now)
            HStack(alignment: .top, spacing: 14) {
                ScrollViewReader { scroll in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            if model.showChanges, !plan.changes.isEmpty { changes(plan, now: now) }
                            if !wide { side(plan, layout, now: now) }
                            ForEach(layout.main) { row($0, now: now) }
                            if layout.main.isEmpty, layout.notStarted.isEmpty {
                                Text("Nothing is ordered yet. Agents appear here as they work.").foregroundStyle(.secondary).padding(.top, 8)
                            }
                        }
                        .padding(.bottom, 16)
                    }
                    .onChange(of: model.focus, initial: true) { _, focus in
                        guard let focus else { return }
                        // After the goal has opened.
                        DispatchQueue.main.async { scroll.scrollTo(focus, anchor: .center); model.focus = nil }
                    }
                }
                if wide {
                    ScrollView { LazyVStack(alignment: .leading, spacing: 0) { side(plan, layout, now: now) }.padding(.bottom, 16) }
                        .frame(width: 290)
                }
            }
        }
        .padding([.horizontal, .top], 16)
    }

    private func head(_ plan: Plan) -> some View {
        @Bindable var model = store.plan
        return HStack(spacing: 10) {
            Text("Everything that is ordered").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader).lineLimit(1)
            Text(plan.counts.total == 1 ? "1 step" : "\(plan.counts.total) steps").font(.callout).foregroundStyle(.secondary).lineLimit(1)
            Spacer(minLength: 8)
            Toggle("Show finished", isOn: $model.showFinished).toggleStyle(.checkbox)
            if plan.groups.contains(where: { $0.goals.contains { $0.hidden == true } }) {
                Toggle("Show hidden", isOn: $model.showHidden).toggleStyle(.checkbox)
            }
            Button("New group…") { ask(.group) }.buttonStyle(QuietButtonStyle())
        }
    }

    private func tiles(_ counts: PlanCounts) -> some View {
        HStack(spacing: 8) {
            tile(counts.done, "done", .green)
            tile(counts.running, "running", Brand.orangeText)
            tile(counts.waiting, "waiting", .primary)
            tile(counts.failed, "failed", counts.failed > 0 ? .red : .primary)
            tile(counts.todo, "to come", .primary)
        }
    }

    private func tile(_ count: Int, _ word: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("\(count)").font(.title2.weight(.bold).monospacedDigit()).foregroundStyle(color)
            Text(word).font(.caption).foregroundStyle(.secondary)
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.05)))
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func since(_ plan: Plan, now: Date) -> some View {
        if let line = plan.sinceLine(now: now) {
            HStack(spacing: 8) {
                Button { store.plan.showChanges.toggle() } label: {
                    HStack(spacing: 6) {
                        Text(line).font(.callout).multilineTextAlignment(.leading)
                        if !plan.changes.isEmpty { Image(systemName: store.plan.showChanges ? "chevron.up" : "chevron.down").font(.caption) }
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain).disabled(plan.changes.isEmpty)
                if !plan.changes.isEmpty { Button("Mark as seen") { Task { await store.plan.markSeen() } }.buttonStyle(QuietButtonStyle()) }
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.05)))
        }
    }

    private func changes(_ plan: Plan, now: Date) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(plan.changes.enumerated()), id: \.offset) { _, change in
                Button { store.plan.reveal(goal: change.goal, step: change.step) } label: {
                    HStack(spacing: 8) {
                        Text(LimitClock.text(change.at, now: now)).monospacedDigit().foregroundStyle(.secondary)
                        StateMark(state: change.to)
                        Text(verbatim: plain(change.title)).lineLimit(1)
                        Text(change.to == .todo ? "to come" : change.to.rawValue).foregroundStyle(.secondary)
                        Spacer(minLength: 0)
                    }
                    .font(.callout).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.primary.opacity(0.12)))
    }

    /// What waits for the owner, then what is not started.
    @ViewBuilder private func side(_ plan: Plan, _ layout: PlanLayout, now: Date) -> some View {
        HStack {
            Text("Waits for you").font(.headline).foregroundStyle(plan.waits.isEmpty ? Color.secondary : Brand.orangeText).accessibilityAddTraits(.isHeader)
            Spacer()
            if !plan.waits.isEmpty { Text("\(plan.waits.count)").font(.callout.weight(.semibold).monospacedDigit()) }
        }
        .padding(.top, 8).padding(.bottom, 4)
        if plan.waits.isEmpty { Text("Nothing waits for you.").font(.callout).foregroundStyle(.secondary) }
        ForEach(Array(plan.waits.enumerated()), id: \.offset) { _, wait in PlanWaitRow(wait: wait, plan: plan, now: now) }
        if !layout.notStarted.isEmpty {
            Text("Not started").font(.headline).foregroundStyle(.secondary).padding(.top, 14).accessibilityAddTraits(.isHeader)
            ForEach(layout.notStarted) { row($0, now: now) }
        }
        if let notes = plan.notes, !notes.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(notes.enumerated()), id: \.offset) { Text(verbatim: $0.element).font(.caption).foregroundStyle(.secondary).textSelection(.enabled) }
            }
            .padding(.top, 14)
        }
    }

    @ViewBuilder private func row(_ row: PlanRow, now: Date) -> some View {
        switch row {
        case .group(let id, let title, let source):
            HStack(spacing: 8) {
                Text(verbatim: plain(title)).font(.headline).lineLimit(1).help(title)
                Spacer(minLength: 8)
                Menu {
                    Button("New goal…") { ask(.goal(group: id)) }
                    Button("Rename…") { ask(.rename(id: id, title: title)) }
                    Button("Hide") { Task { await store.plan.edit(.hide(id: id)) } }
                    if source == .owner { Button("Delete", role: .destructive) { Task { await store.plan.edit(.delete(id: id)) } } }
                } label: { Image(systemName: "ellipsis.circle") }
                    .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel("Group \(title)")
            }
            .padding(.top, 14)
            .contentShape(Rectangle())
            .dropDestination(for: String.self) { dragged, _ in
                guard let goal = dragged.first else { return false }
                Task { await store.plan.drop(goal: goal, onGroup: id) }
                return true
            }
        case .goal(let goal, let last):
            PlanGoalRow(goal: goal, rename: { ask(.rename(id: goal.id, title: goal.title)) }, now: now)
                .padding(.horizontal, 10).padding(.vertical, 7)
                .modifier(CardPart(top: true, bottom: last))
                .padding(.top, 8)
        case .earlier(let goal, let count, let open, let last):
            Button(open ? "Hide the finished steps" : "\(count) steps done") { store.plan.toggleEarlier(goal) }
                .buttonStyle(.link).font(.callout)
                .padding(.horizontal, 27).padding(.vertical, 3)
                .modifier(CardPart(top: false, bottom: last))
        case .step(let goal, let step, let last):
            PlanStepRow(goal: goal, step: step, now: now)
                .padding(.horizontal, 10).padding(.vertical, 3)
                .modifier(CardPart(top: false, bottom: last))
        }
    }
}

/// A goal and its steps look like one card, drawn row by row so that only what is on screen is drawn.
private struct CardPart: ViewModifier {
    let top: Bool, bottom: Bool
    func body(content: Content) -> some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(UnevenRoundedRectangle(topLeadingRadius: top ? 9 : 0, bottomLeadingRadius: bottom ? 9 : 0,
                                               bottomTrailingRadius: bottom ? 9 : 0, topTrailingRadius: top ? 9 : 0).fill(Color.primary.opacity(0.045)))
    }
}

private struct PlanGoalRow: View {
    @Environment(AppStore.self) private var store
    let goal: PlanGoalHeader
    let rename: () -> Void
    let now: Date

    var body: some View {
        let agents = goal.sessionIds.compactMap { store.session($0) }
        let living = agents.filter { $0.state != .done && $0.state != .failed }
        HStack(spacing: 8) {
            Button { store.plan.setOpen(goal.id, !goal.open) } label: {
                HStack(spacing: 7) {
                    Image(systemName: goal.open ? "chevron.down" : "chevron.right").font(.caption2.weight(.bold)).foregroundStyle(.secondary).frame(width: 10)
                    Text(verbatim: plain(goal.title)).font(.callout.weight(.semibold)).lineLimit(1)
                    if let stated = goal.statedAt {
                        Text("stated \(LimitClock.text(stated, now: now))").font(.caption).foregroundStyle(.tertiary).lineLimit(1)
                    }
                    Spacer(minLength: 4)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(([goal.title] + agents.map { "Agent: \(store.title(for: $0))" }).joined(separator: "\n"))
            .accessibilityValue(goal.open ? "open" : "closed")
            if goal.statedAt == nil, let agent = living.first, living.count == 1 { askButton(agent) }
            Text("\(goal.done) of \(goal.total)").font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            Menu {
                ForEach(agents) { agent in
                    Button("Open \(store.title(for: agent))") { store.open(agent: agent.id) }
                }
                ForEach(living) { agent in
                    Button("Ask \(store.title(for: agent)) for its plan") { Task { await store.plan.ask(agent.id) } }
                }
                Divider()
                Button("Rename…", action: rename)
                Button(goal.hidden ? "Show" : "Hide") { Task { await store.plan.edit(goal.hidden ? .show(id: goal.id) : .hide(id: goal.id)) } }
                if let groups = store.plan.plan?.groups, groups.count > 1 {
                    Menu("Move to") {
                        ForEach(groups.filter { $0.id != goal.group }) { group in
                            Button(plain(group.title)) { Task { await store.plan.drop(goal: goal.id, onGroup: group.id) } }
                        }
                    }
                }
                if goal.source == .owner {
                    ForEach(agents) { agent in
                        Button("Remove \(store.title(for: agent)) from this goal") { Task { await store.plan.edit(.unassign(session: agent.id)) } }
                    }
                    Divider()
                    Button("Delete", role: .destructive) { Task { await store.plan.edit(.delete(id: goal.id)) } }
                }
            } label: { Image(systemName: "ellipsis.circle") }
                .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel("Goal \(goal.title)")
        }
        .draggable(goal.id)
        .dropDestination(for: String.self) { dragged, _ in
            guard let other = dragged.first else { return false }
            Task { await store.plan.drop(goal: other, onGoal: goal.id) }
            return true
        }
    }

    private func askButton(_ agent: Session) -> some View {
        Button("Ask for its plan") { Task { await store.plan.ask(agent.id) } }
            .buttonStyle(.link).font(.caption).fixedSize()
            .disabled(store.plan.asking.contains(agent.id) || store.connection != .connected)
    }
}

private struct PlanStepRow: View {
    @Environment(AppStore.self) private var store
    let goal: String
    let step: PlanStep
    let now: Date

    var body: some View {
        let agent = step.sessionId.flatMap { store.session($0) }
        let detail = step.detail(now: now, agent: agent)
        let past = step.state == .done || step.state == .skipped
        HStack(spacing: 8) {
            Button(action: open) {
                HStack(spacing: 8) {
                    StateMark(state: step.stale == true ? .todo : step.state)
                    Text(verbatim: plain(step.title)).strikethrough(step.state == .skipped).foregroundStyle(past ? .secondary : .primary)
                        .lineLimit(1).layoutPriority(1)
                    if let word = step.source.word { Text(word).font(.caption2).foregroundStyle(.tertiary).lineLimit(1).fixedSize() }
                    Spacer(minLength: 8)
                    Text(verbatim: plain(detail)).font(.caption).monospacedDigit()
                        .foregroundStyle(step.state == .failed ? Color.red : Color.secondary).lineLimit(1).truncationMode(.tail)
                }
                .font(.callout).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("\(step.title)\n\(detail)")
            .accessibilityElement(children: .combine)
            if step.state == .waiting, step.waitingFor == "you" || step.source == .session, let agent, agent.question != nil {
                Button("Answer") { store.plan.answer(agent.id) }.buttonStyle(SignalButtonStyle(compact: true))
            } else if step.state == .failed, Plan.target(of: step) != .nothing {
                Button("Open", action: open).buttonStyle(QuietButtonStyle())
            }
        }
        .contextMenu {
            Menu("Set the state") {
                ForEach(PlanState.allCases, id: \.self) { state in
                    Button(state == .todo ? "to come" : state.rawValue) { set(state) }
                }
            }
            if step.source == .owner { Button("Take my word back") { set(nil) } }
        }
    }

    private func open() {
        if let url = store.plan.open(step) { NSWorkspace.shared.open(url) }
    }

    private func set(_ state: PlanState?) {
        Task { await store.plan.edit(.setStep(goal: goal, step: step.id, state: state)) }
    }
}

private struct PlanWaitRow: View {
    @Environment(AppStore.self) private var store
    let wait: PlanWait
    let plan: Plan
    let now: Date

    var body: some View {
        let agent = store.session(wait.sessionId)
        let goal = wait.goal.flatMap { id in plan.groups.flatMap(\.goals).first { $0.id == id }?.title }
        let about = [wait.text, goal, agent.map { store.title(for: $0) }].compactMap { $0 }.filter { $0 != wait.title }
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StateMark(state: .waiting)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: plain(wait.title)).font(.callout.weight(.medium)).lineLimit(2)
                Text(verbatim: plain((about + ["since \(LimitClock.text(wait.since, now: now))"]).joined(separator: " · ")))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(3)
            }
            Spacer(minLength: 4)
            switch wait.kind {
            case "question" where agent != nil:
                Button("Answer") { store.plan.answer(wait.sessionId) }.buttonStyle(SignalButtonStyle(compact: true))
            case "step" where wait.goal != nil && wait.step != nil:
                Button("Show") { store.plan.reveal(goal: wait.goal!, step: wait.step!) }.buttonStyle(QuietButtonStyle())
            case "pull":
                Button("Open") {
                    if agent != nil { store.open(agent: wait.sessionId, panel: .pull) }
                    else if let text = wait.url, let url = URL(string: text), url.scheme == "https" { NSWorkspace.shared.open(url) }
                }.buttonStyle(QuietButtonStyle())
            default: EmptyView()
            }
        }
        .help(([wait.title] + about).joined(separator: "\n"))
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(0.045)))
        .padding(.bottom, 6)
    }
}
