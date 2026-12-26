import Foundation

// Jump anywhere with Cmd-K (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 5).

public enum JumpGroup: String, CaseIterable, Sendable { case agents = "Agents", inbox = "Inbox", act = "Do", settings = "Settings" }

public enum JumpAction: Equatable, Sendable {
    case agent(String)
    case inbox(String)
    case newAgent(task: String)
    case newFromTemplate(String)
    /// `key`: of the question that was listed, so that Yes never goes to another.
    case answerYes(session: String, key: String)
    case questions, refreshInbox, checkUpdates, searchOldWork, plan, branches, timeline, logs
    case finish(String)
    /// "What agents should know" of a project.
    case teach(String)
    case settings(pane: String)
}

public struct JumpEntry: Identifiable, Equatable, Sendable {
    public var id: String
    public var group: JumpGroup
    public var title: String
    /// At the right: a ticket key, a project.
    public var detail: String
    /// Under it: what a Yes would allow.
    public var command: String?
    public var action: JumpAction
    /// The agent it is about, for its dot.
    public var session: Session?
    /// What typed words are looked for in, in lower case.
    var words: String
    var asks = false
    var latest = Date.distantPast
}

public enum JumpSearch {
    public static let perGroup = 6

    /// What Return takes when nothing was chosen.
    public static func preferred(_ results: [JumpEntry]) -> JumpEntry? {
        results.first { if case .newAgent = $0.action { false } else { true } } ?? results.first
    }

    /// Every typed word must occur. A start of a word comes before the middle of one, agents that ask before
    /// others, then the latest; at most six in a group.
    public static func matches(_ entries: [JumpEntry], _ query: String) -> [JumpEntry] {
        let typed = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        var found: [JumpGroup: [(entry: JumpEntry, middle: Int)]] = [:]
        for entry in entries {
            // It takes the typed words as its task.
            // After whatever matches, so that a word typed for something else never starts an agent.
            if case .newAgent = entry.action { found[entry.group, default: []].append((entry, 2)); continue }
            guard typed.allSatisfy({ entry.words.contains($0) }) else { continue }
            found[entry.group, default: []].append((entry, typed.contains { !startsAWord($0, in: entry.words) } ? 1 : 0))
        }
        return JumpGroup.allCases.flatMap { group in
            let sorted = (found[group] ?? []).enumerated().sorted { a, b in
                if a.element.middle != b.element.middle { return a.element.middle < b.element.middle }
                if a.element.entry.asks != b.element.entry.asks { return a.element.entry.asks }
                if a.element.entry.latest != b.element.entry.latest { return a.element.entry.latest > b.element.entry.latest }
                return a.offset < b.offset
            }.map(\.element.entry)
            var shown = Array(sorted.prefix(perGroup))
            // It is always offered.
            if let new = sorted.first(where: { if case .newAgent = $0.action { true } else { false } }), !shown.contains(new) { shown[shown.count - 1] = new }
            return shown
        }
    }

    private static func startsAWord(_ typed: String, in text: String) -> Bool {
        var from = text.startIndex
        while let range = text.range(of: typed, range: from..<text.endIndex) {
            if range.lowerBound == text.startIndex { return true }
            let before = text[text.index(before: range.lowerBound)]
            if !before.isLetter && !before.isNumber { return true }
            from = text.index(after: range.lowerBound)
        }
        return false
    }
}

extension SourceItem {
    /// What names it for a person: a Slack item has only ids that nobody reads, so its channel.
    public var readableId: String {
        if source == .aws { return detail.map(\.typeLabel).flatMap { $0.isEmpty ? nil : $0 } ?? awsKind }
        guard source == .slack else { return number ?? externalId }
        return detail?.facts.first { $0.label == "Channel" }?.text ?? "Slack"
    }
}

extension Session {
    /// The name of the repository's folder.
    public var folderName: String? { repoPath.map { ($0 as NSString).lastPathComponent } }
}

extension AppStore {
    /// What the field shows for what is typed in it.
    public func jumpResults(_ query: String) -> [JumpEntry] {
        let typed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let items = Dictionary(inbox.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let asking = Set(openQuestions.map(\.session.id))
        let agents = sessions.map { agentEntry($0, item: $0.sourceItemId.flatMap { items[$0] }, asks: asking.contains($0.id)) }

        var acts = [JumpEntry(id: "new", group: .act, title: typed.isEmpty ? "New agent" : "New agent: “\(typed)”", detail: "⌘N",
                              action: .newAgent(task: typed), words: "new agent")]
        func act(_ id: String, _ title: String, _ action: JumpAction) {
            acts.append(JumpEntry(id: id, group: .act, title: title, detail: "", action: action, words: title.lowercased()))
        }
        if !typed.isEmpty {
            for question in openQuestions where canAnswerHere(question) && !question.ask.incomplete && (question.ask.kind == .permission ? question.ask.brief : question.ask.kind == .message && question.ask.yesNo) {
                let name = title(for: question.session)
                var entry = JumpEntry(id: "yes-\(question.id)", group: .act, title: "Answer Yes to \(name)", detail: key(for: question.session),
                                      command: question.ask.detail ?? question.ask.text ?? question.ask.title,
                                      action: .answerYes(session: question.session.id, key: question.ask.key), session: question.session,
                                      words: "answer yes to \(name) \(key(for: question.session))".lowercased())
                entry.latest = question.since
                acts.append(entry)
            }
        }
        if !asking.isEmpty || !typed.isEmpty { act("questions", "Questions", .questions) }
        if plan.supported { act("plan", "Plan", .plan) }
        if timeline.supported { act("timeline", "Timeline", .timeline) }
        if logReader.supported { act("logs", "Open a log…", .logs) }
        if search.supported { act("search", "Search old work", .searchOldWork) }
        act("refresh", "Refresh Inbox", .refreshInbox)
        if branches.supported { act("branches", "Branches", .branches) }
        if copies.supported { act("free-disk", "Free disk space", .settings(pane: "Disk")) }
        if !typed.isEmpty {
            for session in sessions where session.state != .done && session.workspaceKind != .scratch {
                act("finish-\(session.id)", "Finish \(title(for: session))", .finish(session.id))
            }
        }
        if updatesSupported != false { act("updates", "Check for updates", .checkUpdates) }

        guard !typed.isEmpty else {
            // Those that ask, then the last used.
            let recent = recentAgents.compactMap { id in agents.first { $0.id == "agent-\(id)" && !$0.asks } }
            let first = agents.filter(\.asks).sorted { $0.latest > $1.latest } + recent
            return Array(first.prefix(JumpSearch.perGroup)) + acts
        }
        let inboxEntries = inbox.filter { !$0.dismissed }.map { item in
            var entry = JumpEntry(id: "inbox-\(item.id)", group: .inbox, title: item.title, detail: item.readableId, action: .inbox(item.id),
                                  words: "\(item.title) \(item.readableId) \(item.source.rawValue)".lowercased())
            entry.latest = item.updatedAt
            return entry
        }
        if templates.supported == true {
            for template in templates.list {
                act("template-\(template.id)", "New agent: \(template.name)", .newFromTemplate(template.id))
            }
        }
        for path in teachProjects {
            act("teach-\(path)", "What agents should know: \(projectTitle(path))", .teach(path))
        }
        let settingsEntries = SettingsPage.shown(templates: templates.supported == true, disk: copies.supported, telemetry: settings.telemetry != nil).map(\.rawValue).map {
            JumpEntry(id: "settings-\($0)", group: .settings, title: $0, detail: "Settings", action: .settings(pane: $0), words: "settings \($0.lowercased())")
        }
        return JumpSearch.matches(agents + inboxEntries + acts + settingsEntries, typed)
    }

    private func agentEntry(_ session: Session, item: SourceItem?, asks: Bool) -> JumpEntry {
        let name = title(for: session)
        let shown = key(for: session)
        var entry = JumpEntry(id: "agent-\(session.id)", group: .agents, title: name, detail: session.folderName.map { "\(shown) · \($0)" } ?? shown,
                              action: .agent(session.id), session: session,
                              words: [session.name, shown, session.folderName, session.branch, item?.title].compactMap { $0 }.joined(separator: " ").lowercased())
        entry.asks = asks
        entry.latest = lastActivity(of: session.id) ?? session.createdAt
        return entry
    }

    /// Does what a line says. Settings pages are the app's: it keeps which one is open.
    public func jump(_ action: JumpAction) {
        jumpShown = false
        switch action {
        case .agent(let id): open(agent: id)
        case .inbox(let id):
            inboxSource = nil; inboxUnseenOnly = false; searchText = ""
            chooseInboxItem(id)
            route = .inbox
        case .newAgent(let task):
            newAgentTask = task
            showNewAgent = true
        case .newFromTemplate(let id):
            newAgentTask = ""
            newAgentTemplate = id
            showNewAgent = true
        case .answerYes(let id, let key):
            // Checked again now: the question listed may have changed since, and a command that is no longer brief is not answered here.
            guard let ask = ask(for: id), ask.key == key, !ask.incomplete, ask.kind != .permission || ask.brief else { return }
            Task { await answer(.yes(auto: false), session: id, question: key) }
        case .questions: route = .questions
        case .plan: route = .plan
        case .timeline: route = .timeline
        case .logs: route = .logs
        case .searchOldWork: search.close(); route = .search
        case .branches: route = .branches
        case .refreshInbox: Task { let errors = await refreshInbox(); if !errors.isEmpty { showToast(errors.joined(separator: "\n"), isError: true) } }
        case .checkUpdates: Task { await checkForUpdates() }
        case .teach(let project): Task { await teach.open(project) }
        case .finish(let id):
            open(agent: id)
            finishRequested = id
        case .settings: route = .settings
        }
    }
}
