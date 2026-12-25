import SwiftUI
import SwitchyardKit

// The plan screen (docs/api.md, "Plan"): the status report that nobody has to ask for. Every title, note and
// reason is an agent's or the owner's text and is shown as typed.

/// An agent's text on one line, as typed: never markup.
private func plain(_ text: String) -> String { text.split(whereSeparator: \.isNewline).joined(separator: " ") }

private func color(_ state: PlanState) -> Color {
    switch state {
    case .done: .green
    // Orange is only for what waits for the owner.
    case .running: .green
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
                    TimelineView(.everyMinute) { time in
                        if area.size.width >= 760 {
                            HStack(spacing: 0) {
                                PlanAgentListView().frame(width: 250)
                                Divider()
                                detail(plan, now: time.date)
                            }
                        } else {
                            VStack(spacing: 0) {
                                PlanAgentPicker().padding([.horizontal, .top], 16).padding(.bottom, 8)
                                detail(plan, now: time.date)
                            }
                        }
                    }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .navigationTitle("Plan")
        // An agent that came or changed may be the one the rule was waiting for.
        .onChange(of: store.plan.agents) { store.plan.settle() }
        .onAppear { store.plan.entered() }
        // Leaving for another screen is told by the route. This is the window: closed, hidden, shown again.
        .background(WindowShown { shown in
            if !shown { store.plan.left() }
            else if store.route == .plan { store.plan.entered() }
        })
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

    /// Everything, or the page of the agent that is picked.
    @ViewBuilder private func detail(_ plan: Plan, now: Date) -> some View {
        if let choice = store.plan.choice, choice != PlanChoice.all {
            // A page of its own for each, so that it starts at its top.
            PlanAgentPage(plan: plan, now: now, rename: { ask(.rename(id: $0, title: $1)) }).id(choice)
        } else {
            GeometryReader { area in board(plan, now: now, wide: area.size.width >= 820) }
        }
    }

    private func board(_ plan: Plan, now: Date, wide: Bool) -> some View {
        let model = store.plan
        let layout = plan.layout(showFinished: model.showFinished, showHidden: model.showHidden, open: model.open, earlier: model.earlier)
        return VStack(alignment: .leading, spacing: 10) {
            head(plan)
            tiles(plan.counts)
            if let stale = plan.staleLine { Text(stale).font(.callout).foregroundStyle(.secondary) }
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
                    ScrollViewReader { scroll in
                        ScrollView { LazyVStack(alignment: .leading, spacing: 0) { side(plan, layout, now: now) }.padding(.bottom, 16) }
                            // A step that is not started is in this column.
                            .onChange(of: model.focus) { _, focus in
                                if let focus { DispatchQueue.main.async { scroll.scrollTo(focus, anchor: .center) } }
                            }
                    }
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
            tile(.done, counts.done, "done", .green)
            tile(.running, counts.running, "running", .primary)
            tile(.waiting, counts.waiting, "waiting", .primary)
            tile(.failed, counts.failed, "failed", counts.failed > 0 ? .red : .primary)
            tile(.todo, counts.todo, "to come", .primary)
        }
    }

    private func tile(_ state: PlanState, _ count: Int, _ word: String, _ color: Color) -> some View {
        Button { store.plan.next(state) } label: {
            VStack(alignment: .leading, spacing: 0) {
                Text("\(count)").font(.title2.weight(.bold).monospacedDigit()).foregroundStyle(color)
                Text(word).font(.caption).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.05)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(count == 0)
        .help("Go to the next step that is \(word)")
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
                if store.plan.has(goal: change.goal, step: change.step) {
                    Button { store.plan.reveal(goal: change.goal, step: change.step) } label: { line(change, now: now) }
                        .buttonStyle(.plain)
                } else {
                    HStack(spacing: 8) {
                        line(change, now: now)
                        Text("no longer in the plan").font(.caption).foregroundStyle(.tertiary).lineLimit(1).fixedSize()
                    }
                }
            }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.primary.opacity(0.12)))
    }

    private func line(_ change: PlanChange, now: Date) -> some View {
        HStack(spacing: 8) {
            Text(LimitClock.text(change.at, now: now)).monospacedDigit().foregroundStyle(.secondary)
            StateMark(state: change.to)
            Text(verbatim: plain(change.title)).lineLimit(1)
            Text(change.to == .todo ? "to come" : change.to.rawValue).foregroundStyle(.secondary).lineLimit(1).fixedSize()
            Spacer(minLength: 0)
        }
        .font(.callout).contentShape(Rectangle())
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

    /// The group, and the goals in it that were hidden one by one.
    private func show(group id: String) {
        let goals = store.plan.plan?.groups.first { $0.id == id }?.goals.map(\.id) ?? []
        Task { for id in [id] + goals { await store.plan.edit(.show(id: id)) } }
    }

    @ViewBuilder private func row(_ row: PlanRow, now: Date) -> some View {
        switch row {
        case .group(let id, let title, let source, let hidden):
            HStack(spacing: 8) {
                Text(verbatim: plain(title)).font(.headline).lineLimit(1).help(title)
                if hidden { Text("hidden").font(.caption).foregroundStyle(.tertiary).fixedSize() }
                Spacer(minLength: 8)
                Menu {
                    Button("New goal…") { ask(.goal(group: id)) }
                    Button("Rename…") { ask(.rename(id: id, title: title)) }
                    if hidden { Button("Show") { show(group: id) } }
                    else { Button("Hide") { Task { await store.plan.edit(.hide(id: id)) } } }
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
            // What a closed goal would hide.
            if !goal.open, goal.failed > 0 {
                Text("\(goal.failed) failed").font(.caption.weight(.semibold)).foregroundStyle(.red).fixedSize()
            }
            if !goal.open, goal.forYou > 0 {
                Text(goal.forYou == 1 ? "1 waits for you" : "\(goal.forYou) wait for you")
                    .font(.caption.weight(.semibold)).foregroundStyle(Brand.orangeText).fixedSize()
            }
            Text("\(goal.done) of \(goal.total)").font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary).fixedSize()
            PlanGoalMenu(goal: goal, rename: rename)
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

/// What can be done with a goal.
private struct PlanGoalMenu: View {
    let goal: PlanGoalHeader
    let rename: () -> Void

    var body: some View {
        Menu { PlanGoalMenuItems(goal: goal, rename: rename) }
        label: { Image(systemName: "ellipsis.circle") }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel("Goal \(goal.title)")
    }
}

/// The same for the button and for the context menu of a heading.
private struct PlanGoalMenuItems: View {
    @Environment(AppStore.self) private var store
    let goal: PlanGoalHeader
    let rename: () -> Void

    var body: some View {
        let agents = goal.sessionIds.compactMap { store.session($0) }
        let living = agents.filter { $0.state != .done && $0.state != .failed }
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
        // Where agents can be assigned: the owner's goals, and any goal that more than one works for.
        if goal.source == .owner || goal.sessionIds.count > 1 {
            ForEach(agents) { agent in
                Button("Remove \(store.title(for: agent)) from this goal") { Task { await store.plan.edit(.unassign(session: agent.id)) } }
            }
        }
        if goal.source == .owner {
            Divider()
            Button("Delete", role: .destructive) { Task { await store.plan.edit(.delete(id: goal.id)) } }
        }
    }
}

struct PlanStepRow: View {
    @Environment(AppStore.self) private var store
    let goal: String
    let step: PlanStep
    let now: Date
    /// On its agent's page: whose it is and where it was said go without saying.
    var alone = false

    var body: some View {
        let agent = step.sessionId.flatMap { store.session($0) }
        let detail = step.detail(now: now, agent: agent, alone: alone)
        let past = step.state == .done || step.state == .skipped
        HStack(spacing: 8) {
            Button(action: open) {
                HStack(spacing: 8) {
                    StateMark(state: step.stale == true ? .todo : step.state)
                    // One line when all of it fits; else the title is cut and who, since when and why go below it.
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) {
                            title(past: past)
                            Spacer(minLength: 8)
                            words(detail).lineLimit(1)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            title(past: past)
                            words(detail).fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .font(.callout).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("\(step.title)\n\(detail)")
            .accessibilityElement(children: .combine)
            if step.state == .waiting, step.waitingFor == "you" || step.source == .session, let agent, agent.question != nil {
                Button("Answer") { store.plan.answer(agent.id) }.buttonStyle(SignalButtonStyle(compact: true))
                    .accessibilityLabel("Answer, \(step.title)").fixedSize()
            } else if step.state == .failed, store.plan.leadsSomewhere(step) {
                Button("Open", action: open).buttonStyle(QuietButtonStyle()).accessibilityLabel("Open, \(step.title)").fixedSize()
            }
        }
        .background(RoundedRectangle(cornerRadius: 5)
            .fill(Color.accentColor.opacity(store.plan.marked == Plan.rowId(goal: goal, step: step.id) ? 0.22 : 0))
            .padding(.horizontal, -5))
        .contextMenu { PlanStateMenu(goal: goal, step: step) }
    }

    private func title(past: Bool) -> some View {
        HStack(spacing: 8) {
            Text(verbatim: plain(step.title)).strikethrough(step.state == .skipped).foregroundStyle(past ? .secondary : .primary)
                .lineLimit(alone ? 3 : 1)
            if !alone, let word = step.shownSource { Text(word).font(.caption2).foregroundStyle(.tertiary).lineLimit(1).fixedSize() }
        }
    }

    private func words(_ detail: String) -> some View {
        Text(verbatim: plain(detail)).font(.caption).monospacedDigit().foregroundStyle(step.state == .failed ? Color.red : Color.secondary)
    }

    private func open() {
        if let url = store.plan.open(step) { NSWorkspace.shared.open(url) }
    }
}

/// The owner's word on a step.
private struct PlanStateMenu: View {
    @Environment(AppStore.self) private var store
    let goal: String
    let step: PlanStep

    var body: some View {
        Menu("Set the state") {
            ForEach(PlanState.allCases, id: \.self) { state in
                Button(state == .todo ? "to come" : state.rawValue) { set(state) }
            }
        }
        if step.source == .owner { Button("Take my word back") { set(nil) } }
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
        let about = [wait.unknownKind, wait.text, goal, agent.map { store.title(for: $0) }].compactMap { $0 }.filter { $0 != wait.title }
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StateMark(state: .waiting)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: plain(wait.title)).font(.callout.weight(.medium)).lineLimit(2)
                Text(verbatim: plain((about + ["since \(LimitClock.text(wait.since, now: now))"]).joined(separator: " · ")))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(3)
            }
            Spacer(minLength: 4)
            switch store.plan.action(of: wait) {
            case .answer(let session):
                Button("Answer") { store.plan.answer(session) }.buttonStyle(SignalButtonStyle(compact: true))
                    .accessibilityLabel("Answer, \(wait.title)")
            case .show(let goal, let step):
                Button("Show") { store.plan.reveal(goal: goal, step: step) }.buttonStyle(QuietButtonStyle())
                    .accessibilityLabel("Show, \(wait.title)")
            case .pull(let session):
                Button("Open") { store.open(agent: session, panel: .pull) }.buttonStyle(QuietButtonStyle())
                    .accessibilityLabel("Open, \(wait.title)")
            case .link(let url):
                Button("Open") { NSWorkspace.shared.open(url) }.buttonStyle(QuietButtonStyle())
                    .accessibilityLabel("Open, \(wait.title)")
            case .nothing(let why):
                if let why { Text(why).font(.caption).foregroundStyle(.tertiary) }
            }
        }
        .help(([wait.title] + about).joined(separator: "\n"))
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(0.045)))
        .padding(.bottom, 6)
    }
}

private func dot(_ tone: PlanAgentTone) -> Color {
    switch tone {
    case .bad: .red
    case .attention: Brand.signalOrange
    case .teal: Brand.teal
    case .good: .green
    case .info: .purple
    case .quiet: .secondary
    }
}

/// Who has something on the plan: the left column. Up and Down move the pick.
private struct PlanAgentListView: View {
    @Environment(AppStore.self) private var store
    @FocusState private var focused: Bool

    var body: some View {
        let list = store.plan.agents
        ScrollViewReader { scroll in
            List(selection: Binding(get: { store.plan.choice }, set: { if let id = $0 { store.plan.choose(id) } })) {
                HStack {
                    Text("All agents")
                    Spacer()
                    Text("\(list.done)/\(list.total)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(list.spoken)
                .accessibilityAddTraits(selected(PlanChoice.all))
                .listRowSeparator(.hidden)
                .tag(PlanChoice.all)
                .id(PlanChoice.all)
                ForEach([PlanAgentGroup.needsYou, .working, .finished], id: \.self) { group in
                    let lines = list.lines.filter { $0.group == group }
                    if !lines.isEmpty {
                        Section(group.title) { ForEach(lines) { row($0).listRowSeparator(.hidden).tag($0.id) } }
                            .listSectionSeparator(.hidden)
                    }
                }
                if list.noAgent { Text("No agent").accessibilityAddTraits(selected(PlanChoice.noAgent)).listRowSeparator(.hidden).tag(PlanChoice.noAgent).id(PlanChoice.noAgent) }
            }
            .focused($focused)
            .onAppear { focused = true }
            // Never because a row is drawn again or the plan is read anew: the owner may have scrolled.
            .onChange(of: store.plan.choice, initial: true) { _, choice in
                if let choice { DispatchQueue.main.async { scroll.scrollTo(choice) } }
            }
        }
    }

    private func selected(_ id: String) -> AccessibilityTraits { store.plan.choice == id ? .isSelected : [] }

    private func row(_ line: PlanAgentLine) -> some View {
        HStack(spacing: 7) {
            Circle().fill(dot(line.tone)).frame(width: 8, height: 8).accessibilityHidden(true)
            Text(verbatim: plain(line.name)).lineLimit(1).help(line.name)
            Spacer(minLength: 4)
            if let count = line.count { Text(count).font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize() }
            if line.badge > 0 { CountBadge(count: line.badge, highlighted: true, tint: Brand.signalOrange) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(line.spoken)
        .accessibilityAddTraits(selected(line.id))
    }
}

/// The list in a narrow window.
private struct PlanAgentPicker: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let list = store.plan.agents
        Picker("Agent", selection: Binding(get: { store.plan.choice ?? PlanChoice.all }, set: { store.plan.choose($0) })) {
            Text("All agents").tag(PlanChoice.all)
            ForEach(list.lines) { Text(verbatim: "\(plain($0.name)) · \($0.group.title.lowercased())").tag($0.id) }
            if list.noAgent { Text("No agent").tag(PlanChoice.noAgent) }
        }
        .labelsHidden()
    }
}

/// One agent: who it is, then what waits for the owner, what failed, what runs, what comes and what is done.
private struct PlanAgentPage: View {
    @Environment(AppStore.self) private var store
    let plan: Plan
    let now: Date
    let rename: (String, String) -> Void

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let head = store.plan.agentHead(now: now) { header(head) }
                    ForEach(store.plan.agentPage) { row($0) }
                }
                .padding(16)
                // Rows as long as they can be read, however wide the window is.
                .frame(maxWidth: 760, alignment: .leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            // About all agents, so it stands apart from this one's page.
            if !plan.changes.isEmpty, let line = plan.sinceLine(now: now) {
                Divider()
                HStack(spacing: 8) {
                    Text(line).font(.caption).foregroundStyle(.secondary)
                    Spacer(minLength: 8)
                    Button("Show changes") { store.plan.showAllChanges() }
                    .buttonStyle(.link)
                    Button("Mark all as seen") { Task { await store.plan.markSeen() } }.buttonStyle(.link)
                }
                .padding(.horizontal, 16).padding(.vertical, 8)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder private func header(_ head: PlanAgentHead) -> some View {
        Text(verbatim: plain(head.name)).font(.title3.weight(.semibold)).lineLimit(2).help(head.name).accessibilityAddTraits(.isHeader)
        Text(verbatim: plain(head.line)).font(.callout).foregroundStyle(.secondary).padding(.top, 2)
        if let failure = head.failure { Text(verbatim: plain(failure)).font(.callout).foregroundStyle(.red).lineLimit(3).help(failure).textSelection(.enabled).padding(.top, 2) }
        if head.canOpen, let id = store.plan.choice {
            HStack(spacing: 10) {
                Button("Open agent") { store.open(agent: id) }.buttonStyle(QuietButtonStyle())
                if head.canAsk {
                    Button("Ask for its plan") { Task { await store.plan.ask(id) } }
                        .buttonStyle(.link)
                        .disabled(store.plan.asking.contains(id) || store.connection != .connected)
                }
            }
            .padding(.top, 8)
        }
        if let goal = head.goal { PlanGoalHeading(goal: goal, small: false, rename: { rename(goal.id, goal.title) }).padding(.top, 12) }
    }

    private func title(_ kind: PlanAgentSection) -> String {
        switch kind {
        case .waits: "Waits for you"
        case .failed: "Failed"
        case .now: "Now"
        case .next: "Next"
        case .done: "Done"
        }
    }

    @ViewBuilder private func row(_ row: PlanAgentRow) -> some View {
        switch row {
        case .section(let kind, let count, let skipped, let open):
            let words = title(kind) + (count > 0 ? " \(count)" : "") + (skipped > 0 ? " · \(skipped) skipped" : "")
            let ink: Color = kind == .waits ? Brand.orangeText : kind == .failed ? .red : .secondary
            Group {
                if let open {
                    Button { store.plan.unfold("done") } label: {
                        HStack(spacing: 6) {
                            Image(systemName: open ? "chevron.down" : "chevron.right").font(.caption2.weight(.bold))
                            Text(words)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(open ? "open" : "closed")
                } else {
                    Text(words)
                }
            }
            .font(.callout.weight(.semibold)).foregroundStyle(ink).accessibilityAddTraits(.isHeader)
            .padding(.top, 16).padding(.bottom, 6)
        case .goal(_, let goal):
            PlanGoalHeading(goal: goal, small: true, rename: { rename(goal.id, goal.title) }).padding(.top, 4).padding(.bottom, 4)
        case .wait(_, let wait, let step):
            PlanAgentWaitRow(wait: wait, step: step, now: now)
        case .step(let goal, let step, let first, let last):
            PlanStepRow(goal: goal, step: step, now: now, alone: true)
                .padding(.horizontal, 10).padding(.vertical, 5)
                .modifier(CardPart(top: first, bottom: last))
        case .more(let rest, let open):
            Button(open ? "Show less" : "\(rest) more to come") { store.plan.unfold("next") }
                .buttonStyle(.link).font(.callout).padding(.horizontal, 10).padding(.top, 4)
        case .empty:
            Text("No steps yet.").font(.callout).foregroundStyle(.secondary).padding(.top, 16)
        }
    }
}

/// A goal's title on an agent's page. Its menu shows under the pointer or with the keyboard's focus.
private struct PlanGoalHeading: View {
    let goal: PlanGoalHeader
    let small: Bool
    let rename: () -> Void
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            Text(verbatim: plain(goal.title)).font(small ? .callout : .callout.weight(.semibold))
                .foregroundStyle(small ? .secondary : .primary).lineLimit(1).help(goal.title)
            Spacer(minLength: 8)
            // Not 0: that takes it out of the focus order and away from VoiceOver.
            PlanGoalMenu(goal: goal, rename: rename).focused($focused).opacity(hovering || focused ? 1 : 0.02)
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .contextMenu { PlanGoalMenuItems(goal: goal, rename: rename) }
    }
}

/// What waits for the owner, on its agent's page: the agent goes without saying.
private struct PlanAgentWaitRow: View {
    @Environment(AppStore.self) private var store
    let wait: PlanWait
    /// The step it is about, which then stands nowhere else on the page.
    let step: PlanWaitStep?
    let now: Date

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: plain(wait.heading)).font(.callout.weight(.semibold)).lineLimit(3)
                ForEach(Array(wait.lines(step: step?.step).enumerated()), id: \.offset) {
                    Text(verbatim: plain($0.element)).font(.callout).fixedSize(horizontal: false, vertical: true)
                }
                Text("since \(LimitClock.text(wait.since, now: now))").font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            action
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Brand.signalOrange.opacity(0.6)))
        .padding(.bottom, 6)
        .contentShape(Rectangle())
        .contextMenu {
            if let step { PlanStateMenu(goal: step.goal, step: step.step) }
        }
    }

    @ViewBuilder private var action: some View {
        switch store.plan.pageAction(of: wait, step: step) {
        case .answer(let session):
            Button("Answer") { store.plan.answer(session) }.buttonStyle(SignalButtonStyle(compact: true))
                .accessibilityLabel("Answer, \(wait.title)")
        case .show:
            // The step stands here already: this does what a click on it would.
            if let step { opening { if let url = store.plan.open(step.step) { NSWorkspace.shared.open(url) } } }
        case .pull(let session):
            opening { store.open(agent: session, panel: .pull) }
        case .link(let url):
            opening { NSWorkspace.shared.open(url) }
        case .nothing(let why):
            if let why { Text(why).font(.caption).foregroundStyle(.tertiary) }
        }
    }

    private func opening(_ open: @escaping () -> Void) -> some View {
        Button("Open", action: open).buttonStyle(QuietButtonStyle()).accessibilityLabel("Open, \(wait.title)")
    }
}

/// Tells whether the window that holds it is shown: a closed or hidden window keeps its views.
struct WindowShown: NSViewRepresentable {
    let changed: (Bool) -> Void
    func makeNSView(context: Context) -> Watcher { Watcher() }
    func updateNSView(_ view: Watcher, context: Context) { view.changed = changed }

    final class Watcher: NSView {
        var changed: (Bool) -> Void = { _ in }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self)
            guard let window else { return }
            for name in [NSWindow.willCloseNotification, NSWindow.didMiniaturizeNotification] {
                center.addObserver(self, selector: #selector(hid), name: name, object: window)
            }
            for name in [NSWindow.didBecomeKeyNotification, NSWindow.didDeminiaturizeNotification] {
                center.addObserver(self, selector: #selector(shown), name: name, object: window)
            }
            center.addObserver(self, selector: #selector(hid), name: NSApplication.didHideNotification, object: nil)
            center.addObserver(self, selector: #selector(shown), name: NSApplication.didUnhideNotification, object: nil)
        }

        @objc private func hid() { changed(false) }
        @objc private func shown() { changed(true) }
    }
}
