import SwiftUI
import SwitchyardKit

struct RootView: View {
    @Environment(AppStore.self) private var store
    @State private var idealSidebar: Double?

    var body: some View {
        @Bindable var store = store
        NavigationSplitView {
            SidebarView()
                .navigationSplitViewColumnWidth(min: 210, ideal: min(max(idealSidebar ?? store.sidebarWidth ?? 240, 210), 320), max: 320)
                .background(GeometryReader { geo in
                    Color.clear.onChange(of: geo.size.width) { _, w in
                        if w > 100 { store.sidebarWidth = Double(w) }
                    }
                })
                .onAppear { if idealSidebar == nil { idealSidebar = store.sidebarWidth ?? 240 } }
        } detail: {
            DetailView()
                .safeAreaInset(edge: .top, spacing: 0) {
                    TopBanners()
                }
        }
        .searchable(text: $store.searchText, placement: .toolbar, prompt: "Search agents and inbox")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                NewAgentToolbarButton()
            }
        }
        .overlay { JumpOverlay() }
        .background(WindowFrameAutosave())
        .sheet(isPresented: $store.showNewAgent) { NewAgentSheet() }
        .sheet(isPresented: Binding(get: { store.collisions.isPanelOpen }, set: { store.collisions.isPanelOpen = $0 })) { CollisionPanel() }
        .sheet(item: Binding(get: { store.teach.shown.map(ShownProject.init) }, set: { store.teach.shown = $0?.id })) { TeachSheet(project: $0.id) }
        .sheet(item: Binding(get: { store.templates.proposal }, set: { store.templates.proposal = $0 })) { SaveTemplateSheet(template: $0) }
        .overlay(alignment: .bottomTrailing) { ToastView() }
        .confirmation(isPresented: Binding(get: { store.toolFiles.confirmingLeave }, set: { _ in }),
                      title: "Save your changes to \(store.toolFiles.current?.file.title ?? "the file")?",
                      message: "The file has edits that are not saved yet.",
                      onClosed: { Task { await store.toolFiles.resolveLeave(.cancel) } }) {
            let files = store.toolFiles
            return [
                ConfirmationButton(title: "Save") { Task { await files.resolveLeave(.save) } },
                ConfirmationButton(title: "Discard changes", role: .destructive) { Task { await files.resolveLeave(.discard) } },
                ConfirmationButton(title: "Keep editing", role: .cancel) { Task { await files.resolveLeave(.cancel) } },
            ]
        }
        .confirmation(store.removalQuestion, onEnded: { store.cancelRemoval() })
        .confirmation(store.pendingStop)
        .background(TerminalPruner())
    }
}

/// Agents change several times a second while they work. Whatever reads them must not be the window's
/// root view, which describes the toolbar too: that doubled the main thread's work, and typing waits for it.
private struct TerminalPruner: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    var body: some View {
        Color.clear.onChange(of: store.sessions.map(\.id)) { _, ids in model.terminals.prune(keeping: Set(ids)) }
    }
}

private struct TopBanners: View {
    @Environment(AppStore.self) private var store
    /// A terminal is shown even before Core was reached, and then this banner is what says so and starts Core.
    private var showsTerminal: Bool { if case .terminal = store.route { true } else { false } }
    var body: some View {
        VStack(spacing: 0) {
            if store.updatePresentation.kind == .restarting {
                RestartingBanner()
            } else if store.hasLoaded || showsTerminal, case .disconnected(let reason) = store.connection {
                DisconnectedBanner(reason: reason)
            }
            UpdateBanner()
        }
    }
}

private struct NewAgentToolbarButton: View {
    @Environment(AppStore.self) private var store
    var body: some View {
        NewAgentButton { store.showNewAgent = true }
            .disabled(store.connection != .connected)
            .help("Start an agent with no ticket (Command-N)")
    }
}

/// The one prominent button in the toolbar: a full orange button with its name, not a small plus.
struct NewAgentButton: View {
    let action: () -> Void
    var body: some View {
        let button = Button(action: action) {
            Label("New Agent", systemImage: "plus").labelStyle(.titleAndIcon).fontWeight(.semibold).foregroundStyle(Brand.carbonBlack)
        }
        if #available(macOS 26, *) { button.buttonStyle(.glassProminent).tint(Brand.signalOrange) }
        else { button.buttonStyle(.borderedProminent).tint(Brand.signalOrange) }
    }
}

struct ToastView: View {
    @Environment(AppStore.self) private var store
    var body: some View {
        if let toast = store.toast {
            HStack(spacing: 8) {
                Image(systemName: toast.isError ? "exclamationmark.octagon.fill" : "checkmark.circle.fill")
                    .foregroundStyle(toast.isError ? .red : .green)
                Text(toast.message).textSelection(.enabled).lineLimit(4)
                if let copy = toast.copy {
                    Button("Copy path") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(copy, forType: .string) }
                        .controlSize(.small).fixedSize()
                }
                Button { store.toast = nil } label: { Image(systemName: "xmark") }.buttonStyle(.plain)
            }
            .padding(10)
            .frame(maxWidth: 460)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
            .shadow(radius: 6, y: 2)
            .padding(14)
            .transition(.move(edge: .bottom).combined(with: .opacity))
            .id(toast.id)
        }
    }
}

private struct ShownProject: Identifiable { let id: String }

struct DetailView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        // The owner's own terminals work without Core.
        if case .terminal(let id) = store.route {
            PlainTerminalView(id: id)
        } else if !store.hasLoaded, case .disconnected(let reason) = store.connection {
            CoreUnavailableView(reason: reason)
        } else if !store.hasLoaded {
            VStack(spacing: 10) { ProgressView(); Text("Connecting to Switchyard Core").foregroundStyle(.secondary) }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            screen
        }
    }

    // Without the full-size frame a screen that is shorter than the window (a filter row and a short
    // message) is centred together with the banner inset, leaving a blank band at the top.
    @ViewBuilder private var screen: some View {
        Group {
            switch store.route {
            case .questions: QuestionsScreen()
            case .plan: PlanView()
            case .timeline: AgentTimelineView()
            case .logs: LogReaderView()
            case .inbox: InboxView()
            case .boards: BoardsView()
            case .agent(let id):
                if let session = store.session(id) { AgentView(session: session) }
                else { EmptyState(title: "Agent not found", symbol: "questionmark.folder", message: "It may have been discarded.") }
            case .terminal(let id): PlainTerminalView(id: id)
            case .usage: UsageView()
            case .machine: MachineView()
            case .branches: BranchesView()
            case .extensions: ExtensionsView()
            case .hosts: HostsView()
            case .routines: RoutinesView()
            case .search: SearchView()
            case .settings: SettingsView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

/// Shown when Core has never been reachable in this run.
struct CoreUnavailableView: View {
    @Environment(AppStore.self) private var store
    let reason: String
    @State private var starting = false
    @State private var startError: String?

    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "bolt.horizontal.circle").font(.system(size: 44)).foregroundStyle(Brand.orangeText)
            Text("Switchyard Core is not running").font(.title2.weight(.semibold))
            Text("The app shows live agents from Core, a background service that normally starts when you log in.")
                .foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 420)
            VStack(spacing: 2) {
                Text(store.socketPath).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                Text(reason).font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                Button { Task { await start() } } label: {
                    HStack(spacing: 6) { if starting { ProgressView().controlSize(.small) }; Text("Start Switchyard Core") }
                }
                .buttonStyle(SignalButtonStyle())
                .disabled(starting)
                Button("Try again") { store.retryConnection() }
            }
            if let startError {
                Text(startError).font(.callout).foregroundStyle(.red).textSelection(.enabled).frame(maxWidth: 520)
            }
            Text("The app keeps trying to connect and will load as soon as Core is up.").font(.caption).foregroundStyle(.tertiary)
        }
        .padding(30)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // An update can leave the job missing: the app starts it by itself, once per run.
        .task { await CoreAutoStart.run(store: store, after: 0) { await start() } }
    }

    private func start() async {
        starting = true
        startError = await CoreLauncher.kickstart()
        starting = false
        store.retryConnection()
    }
}

/// Once per run, for both screens that say that Core is away (see CoreStartPolicy).
@MainActor private enum CoreAutoStart {
    static var tried = false

    static func run(store: AppStore, after seconds: Int, start: () async -> Void) async {
        if seconds > 0 { try? await Task.sleep(for: .seconds(seconds)) }
        guard !Task.isCancelled,
              CoreStartPolicy.mayStartInstalledCore(environment: ProcessInfo.processInfo.environment),
              CoreStartPolicy.startsByItself(alreadyTried: tried, updateInstalling: store.updateStatus?.phase == .installing)
        else { return }
        tried = true
        await start()
    }
}

/// Shown above everything when the connection drops after a successful load.
struct DisconnectedBanner: View {
    @Environment(AppStore.self) private var store
    let reason: String
    @State private var starting = false
    @State private var startError: String?

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "bolt.slash.fill").foregroundStyle(.red)
            VStack(alignment: .leading, spacing: 0) {
                Text("Disconnected from Switchyard Core. Showing the last known state; actions are paused.").font(.callout.weight(.medium))
                Text(startError ?? reason).font(.caption).foregroundStyle(startError == nil ? Color.secondary : Color.red).lineLimit(2).textSelection(.enabled)
            }
            Spacer()
            Button("Start Switchyard Core") {
                Task { starting = true; startError = await CoreLauncher.kickstart(); starting = false; store.retryConnection() }
            }.disabled(starting)
            Button("Retry") { store.retryConnection() }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(.red.opacity(0.12))
        .overlay(alignment: .bottom) { Divider() }
        // An update that could not register the job again leaves the app open and disconnected.
        .task { await CoreAutoStart.run(store: store, after: CoreStartPolicy.startAfterSeconds) { starting = true; startError = await CoreLauncher.kickstart(); starting = false; store.retryConnection() } }
    }
}

struct SidebarView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        @Bindable var store = store
        List(selection: Binding(get: { store.route }, set: { if let r = $0 { go(to: r) } })) {
            // Only while something is open, or while it is the screen shown.
            if !store.openQuestions.isEmpty || store.route == .questions {
                QuestionsRow().tag(Route.questions)
            }
            if store.plan.supported {
                Label("Plan", systemImage: "checklist")
                    .badge(store.plan.plan?.waits.count ?? 0)
                    .tag(Route.plan)
            }
            if store.timeline.supported { Label("Timeline", systemImage: "chart.bar.xaxis").tag(Route.timeline) }
            if store.logReader.supported { Label("Logs", systemImage: "doc.text.magnifyingglass").tag(Route.logs) }
            Label("Inbox", systemImage: "tray.full")
                .badge(store.unseenCount)
                .tag(Route.inbox)
            if store.routines.supported {
                Label("Routines", systemImage: "repeat")
                    .badge(store.routines.proposalCount)
                    .tag(Route.routines)
            }
            if store.boards.shown { Label("Jira boards", systemImage: "rectangle.split.3x1").tag(Route.boards) }
            if store.search.supported {
                Label("Search old work", systemImage: "clock.arrow.circlepath").tag(Route.search)
            }

            CollisionNotices()

            Section {
                if store.sessions.isEmpty {
                    Text(store.hasLoaded ? "No agents yet. Start one with New agent or from the Inbox." : "Waiting for Core")
                        .font(.callout).foregroundStyle(.secondary)
                }
                let sections = store.sidebarSections
                ForEach(sections) { section in
                    GroupHeader(section: section)
                    ForEach(section.agents) { AgentRow(session: $0).tag(Route.agent($0.id)) }
                }
                if store.saysStepListsAreOff {
                    Text("No agent keeps a step list. Turn it on in Settings.").font(.caption).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true).selectionDisabled()
                }
                if !store.sessions.isEmpty && sections.isEmpty {
                    Text("No agents match the search.").font(.callout).foregroundStyle(.secondary)
                }
            } header: {
                HStack {
                    Text("AI Agents")
                    Spacer()
                    Menu { GroupingPicker(store: store) } label: { Image(systemName: "line.3.horizontal.decrease") }
                        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                        .help("Group agents by")
                        .accessibilityLabel("Group agents by")
                }
            }

            TerminalsSection(go: go(to:))

            Section {
                if store.branches.supported { Label("Branches", systemImage: "arrow.triangle.branch").tag(Route.branches) }
                Label("Usage", systemImage: "chart.bar").tag(Route.usage)
                Label("Machine", systemImage: "cpu").tag(Route.machine)
                Label("Skills & Plugins", systemImage: "puzzlepiece.extension").tag(Route.extensions)
                Label("Hosts", systemImage: "server.rack").tag(Route.hosts)
                Label("Settings", systemImage: "gearshape").tag(Route.settings)
            }
        }
        .listStyle(.sidebar)
        // The Delete key on the selected finished agent asks to remove it from the list.
        .onDeleteCommand {
            if case .agent(let id) = store.route { store.requestRemoval(of: [id]) }
        }
        .modifier(SidebarFooter(footer: footer))
    }

    private var footer: some View {
        VStack(spacing: 4) {
        LimitsFooter()
        HStack {
            Circle().fill(connectionColor).frame(width: 7, height: 7)
            Text(connectionText).font(.caption).foregroundStyle(.secondary)
            Spacer()
            if store.usageToday.total.estimatedCostUsd > 0 || !store.usageToday.unpricedModels.isEmpty {
                Text(store.usageToday.total.estimatedCostUsd > 0 ? "\(formatCost(store.usageToday.total.estimatedCostUsd)) today" : "cost unknown")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                    .help(costText(store.usageToday))
            }
        }
        // A line of its own: the one above is full when the sidebar is narrow.
        if let version = AppVersion.current {
            Text(verbatim: "Switchyard \(version)").font(.caption).foregroundStyle(.secondary).lineLimit(1).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
    }

    /// Leaving the Global files with unsaved edits asks first.
    private func go(to route: Route) {
        guard route != store.route else { return }
        if store.route == .extensions, store.toolsSection == .files { store.toolFiles.askBeforeLeaving { store.route = route } }
        else { store.route = route }
    }

    private var connectionColor: Color {
        switch store.connection { case .connected: return .green; case .connecting: return .yellow; case .disconnected: return .red }
    }
    private var connectionText: String {
        switch store.connection { case .connected: return "Core connected"; case .connecting: return "Connecting"; case .disconnected: return "Core offline" }
    }
}

private struct QuestionsRow: View {
    @Environment(AppStore.self) private var store
    var body: some View {
        let count = store.openQuestions.count
        HStack {
            Label("Questions", systemImage: "questionmark.bubble")
            Spacer()
            if count > 0 { CountBadge(count: count, highlighted: true) }
        }
    }
}

private struct GroupHeader: View {
    @Environment(AppStore.self) private var store
    let section: SidebarSection

    var body: some View {
        // Only the group by state says by itself that somebody is waited for.
        let waiting = section.kind == .state(.waitingOnMe)
        let onlyFinished = section.agents.allSatisfy(\.isFinishedTurn)
        HStack(spacing: 6) {
            if case .project(let path) = section.kind, let color = store.projectColors[path] {
                RoundedRectangle(cornerRadius: 2).fill(color.color).frame(width: 9, height: 9).accessibilityLabel(color.title)
            }
            Text(verbatim: waiting || isState ? section.title.uppercased() : section.title)
                .font(isState ? .caption2.weight(.semibold) : .caption.weight(.semibold))
                .foregroundStyle(waiting ? (onlyFinished ? Brand.tealText : Brand.orangeText) : .secondary)
                .lineLimit(1).truncationMode(.middle)
            Spacer()
            // What waits to be told to the agents of this project.
            if case .project(let path) = section.kind, store.teach.count(path) > 0 {
                Button { Task { await store.teach.open(path) } } label: { Label("\(store.teach.count(path))", systemImage: "lightbulb").font(.caption2) }
                    .buttonStyle(.plain).foregroundStyle(.secondary).help("What agents should know")
            }
            CountBadge(count: section.agents.count, highlighted: waiting, tint: onlyFinished ? Brand.teal : Brand.signalOrange)
        }
        .padding(.top, 6)
        .contentShape(Rectangle())
        .selectionDisabled()
        .help(projectPath)
        .contextMenu {
            if section.kind == .state(.done), store.removeSupported != false {
                Button("Remove all finished") { store.requestRemoval(of: store.finishedAgentIDs) }
            }
            if case .project(let path) = section.kind, store.projectsSupported == true { ProjectColorMenu(path: path) }
            if case .project(let path) = section.kind, store.teachProjects.contains(path) { TeachMenuButton(project: path) }
        }
    }

    private var isState: Bool { if case .state = section.kind { true } else { false } }
    private var projectPath: String { if case .project(let path) = section.kind { path } else { "" } }
}

private struct AgentRow: View {
    @Environment(AppStore.self) private var store
    let session: Session
    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 6) {
                Text(store.title(for: session)).fontWeight(.medium).lineLimit(1)
                if session.workspaceKind == .scratch { Image(systemName: "pencil.and.scribble").font(.caption2).foregroundStyle(.secondary) }
                Spacer(minLength: 0)
                WorkingTime(session: session)
            }
            HStack(spacing: 4) {
                Circle().fill(session.dotColor).frame(width: 6, height: 6).accessibilityHidden(true)
                Text(store.key(for: session)).font(.caption2.monospaced())
                Text("·")
                Text(verbatim: session.state == .waitingOnMe ? AgentAsk.words(for: session) : session.state.label)
                if store.running.supported, let servers = session.running, servers > 0 {
                    // Leads to "Left running", where each can be opened or stopped.
                    Button(servers == 1 ? "· 1 server" : "· \(servers) servers") { store.route = .machine }
                        .buttonStyle(.plain).underline().help("Shows what is left running")
                }
            }
            .font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            if let routine = session.routine {
                Label { Text(verbatim: CopyText.visible(routine.name)) } icon: { Image(systemName: "repeat") }
                    .font(.caption2).foregroundStyle(.secondary).lineLimit(1).accessibilityLabel("Routine \(CopyText.visible(routine.name))")
            }
            // Only what the owner named: "production" must be seen from the list.
            let marked = store.accountParts(of: session).filter { $0.colour != nil }
            if !marked.isEmpty { HStack(spacing: 4) { ForEach(marked) { AccountChip(part: $0) } } }
            RowProgress(session: session)
            if let stop = session.limitStop {
                TimelineView(.everyMinute) { time in
                    Text(stop.line(now: time.date)).font(.caption2.weight(.semibold)).foregroundStyle(ItemTone.attention.ink).lineLimit(2)
                }
            }
            if store.shownCircles(session) != nil {
                Label("Seems to go in circles", systemImage: "arrow.triangle.2.circlepath")
                    .font(.caption2.weight(.semibold)).foregroundStyle(ItemTone.attention.ink)
                    .padding(.horizontal, 5).padding(.vertical, 1)
                    .background(RoundedRectangle(cornerRadius: 4).fill(Color.yellow.opacity(0.18)))
            }
        }
        .padding(.vertical, 1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .projectBar(session, inset: -7)
        .help(([store.ask(for: session.id)?.summary ?? store.title(for: session)] + store.accountParts(of: session).map(\.text)).joined(separator: "\n"))
        // A menu cannot ask while it opens: the pointer comes to the row first.
        .onHover { inside in
            if store.engineSwitch.shows(session) { store.engineSwitch.pointer(on: session.id, inside) }
        }
        .contextMenu {
            if store.projectsSupported == true {
                Button(session.pinned ? "Unpin" : "Pin") { Task { await store.setPinned(session.id, !session.pinned) } }
                Menu("Project Colour") { ProjectColorMenu(path: session.projectPath) }
            }
            if let path = session.repoPath, store.teachProjects.contains(path) { TeachMenuButton(project: path) }
            if store.circlesSupported && session.circlesQuiet {
                Button("Watch for circles again") { Task { await store.setCirclesQuiet(session.id, false) } }
            }
            if store.templates.supported == true {
                Button("Save as template…") { Task { store.templates.proposal = await store.templates.fromSession(session.id) } }
            }
            if store.engineSwitch.shows(session), !EngineSwitchModel.plus(session, options: []).isEmpty {
                Menu("Continue with another engine") { ContinueWithEngines(session: session, options: store.engineSwitch.menuOptions[session.id] ?? []) }
            }
            if store.canRemove(session) {
                Button("Remove from list") { store.requestRemoval(of: [session.id]) }
            }
        }
    }
}

/// Remembers the window position and size between launches (AppKit's own frame autosave).
struct WindowFrameAutosave: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { Anchor() }
    func updateNSView(_ nsView: NSView, context: Context) {}
    private final class Anchor: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            window?.setFrameAutosaveName("SwitchyardMainWindow")
        }
    }
}


/// The line under the sidebar's list. In a short window the list scrolls below it and must not show through: the
/// system's own bar for that (macOS 26) fades the list out the way its sidebars do; before that a material does.
private struct SidebarFooter<Footer: View>: ViewModifier {
    let footer: Footer

    func body(content: Content) -> some View {
        if #available(macOS 26, *) {
            content.safeAreaBar(edge: .bottom, spacing: 0) { footer }.scrollEdgeEffectStyle(.hard, for: .bottom)
        } else {
            content.safeAreaInset(edge: .bottom, spacing: 0) { footer.background(.bar) }
        }
    }
}
