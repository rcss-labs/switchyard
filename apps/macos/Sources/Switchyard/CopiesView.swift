import SwiftUI
import SwitchyardKit

// Settings, Disk: the old copies of the code (design 22). The one screen from which the owner deletes folders:
// a row says why it is kept, and nothing goes without the confirmation that shows every path.

struct CopiesPane: View {
    @Environment(AppStore.self) private var store
    @State private var showAll = false
    /// The copies whose file names are shown.
    @State private var open: Set<String> = []
    @State private var question: ConfirmationQuestion?

    var body: some View {
        let model = store.copies
        TimelineView(.everyMinute) { time in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 16) {
                    Panel("Old copies of the code") { card(model, now: time.date) }
                    if !model.removed.isEmpty { Panel("Removed in the last 7 days") { removed(model) } }
                }
                .padding(16).frame(maxWidth: 720, alignment: .leading).frame(maxWidth: .infinity)
            }
        }
        .task(id: store.connection) { if store.connection == .connected { await model.load() } }
        .onDisappear { model.cancel() }
        .confirmation(question, onEnded: { question = nil })
        .sheet(isPresented: Binding(get: { model.confirmation != nil }, set: { if !$0 { model.cancel() } })) { CopiesConfirmationSheet() }
    }

    // MARK: The card

    @ViewBuilder private func card(_ model: CopiesModel, now: Date) -> some View {
        let rows = model.rows, shown = model.shownRows(all: showAll)
        VStack(alignment: .leading, spacing: 8) {
            header(model, rows: rows, now: now)
            if let notice = model.notice { note(notice, icon: "exclamationmark.triangle", color: ItemTone.attention.ink) }
            if let error = model.error {
                HStack {
                    note(error, icon: "exclamationmark.triangle", color: ItemTone.bad.ink)
                    Spacer(minLength: 8)
                    Button("Try again") { Task { await model.load() } }.buttonStyle(QuietButtonStyle())
                }
            }
            if let result = model.resultText {
                HStack(alignment: .firstTextBaseline) {
                    note(result, icon: "checkmark.circle", color: .primary)
                    Spacer(minLength: 8)
                    Button("OK") { model.dismissResult() }.buttonStyle(QuietButtonStyle())
                }
            }
            ForEach(model.notListed, id: \.self) { note("Not listed: " + CopyText.visible($0), icon: "desktopcomputer.trianglebadge.exclamationmark", color: .secondary) }
            if model.list == nil {
                if model.loading { HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Looking at the copies…").foregroundStyle(.secondary) } }
            } else if rows.isEmpty {
                Text("There is no old copy of the code.").foregroundStyle(.secondary)
            }
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(shown) { copy in
                    Divider()
                    row(copy, model: model, now: now)
                }
            }
            if rows.count > shown.count { Button("Show \(rows.count - shown.count) more") { showAll = true }.buttonStyle(QuietButtonStyle()) }
            Divider()
            foot(model, rows: rows)
        }
    }

    private func header(_ model: CopiesModel, rows: [WorkCopy], now: Date) -> some View {
        let removable = rows.filter(\.removable).count
        let oldest = rows.compactMap(\.measuredAt).min()
        return HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                if model.list != nil {
                    Text(verbatim: CopyFigures.total(rows)).font(.title3.weight(.semibold)).monospacedDigit()
                    Text(removable == 1 ? "1 is merged and has no changes" : "\(removable) are merged and have no changes")
                        .font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 8)
            if model.measuring {
                ProgressView().controlSize(.small)
                Text("Measuring…").font(.caption).foregroundStyle(.secondary)
            } else {
                if let oldest, now.timeIntervalSince(oldest) > 300 {
                    Text("measured \(oldest.formatted(.relative(presentation: .numeric)))").font(.caption).foregroundStyle(.secondary)
                }
                Button("Measure again") { Task { await model.load(measure: true) } }.buttonStyle(QuietButtonStyle())
                    .disabled(model.busy || model.loading)
            }
        }
    }

    private func row(_ copy: WorkCopy, model: CopiesModel, now: Date) -> some View {
        let state = model.rowState(copy.id)
        let session = copy.sessionId.flatMap { store.session($0) }
        let names = copy.onlyHere.flatMap(\.names)
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Group {
                    if let session {
                        Button { store.open(agent: session.id) } label: { Text(verbatim: copy.label).lineLimit(1).truncationMode(.middle) }
                            .buttonStyle(.plain).help("Open the agent. " + CopyText.visible(copy.path))
                    } else {
                        Text(verbatim: copy.label).lineLimit(1).truncationMode(.middle).help(CopyText.visible(copy.path))
                    }
                }
                .font(.callout.weight(.semibold))
                Text(verbatim: copy.summary(now: now)).font(.caption).foregroundStyle(.secondary).lineLimit(open.contains(copy.id) ? nil : 2)
                if open.contains(copy.id) {
                    ForEach(Array(names.enumerated()), id: \.offset) { Text(verbatim: CopyText.visible($0.element)).font(.caption.monospaced()).textSelection(.enabled) }
                }
                if let state { stateLine(state) }
            }
            .opacity(copy.removable || state != nil ? 1 : 0.65)
            Spacer(minLength: 8)
            if !names.isEmpty {
                Button(open.contains(copy.id) ? "Hide" : "Show") { if open.remove(copy.id) == nil { open.insert(copy.id) } }
                    .buttonStyle(.link).font(.caption)
            }
            Text(verbatim: copy.sizeText).font(.callout.monospacedDigit()).foregroundStyle(copy.bytes == nil ? .secondary : .primary)
                .frame(minWidth: 96, alignment: .trailing)
            menu(copy, model: model, session: session)
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private func stateLine(_ state: CopyRowState) -> some View {
        Group {
            switch state {
            case .removing: HStack(spacing: 6) { ProgressView().controlSize(.mini); Text("Removing…") }
            case .waiting: Text("Waiting its turn").foregroundStyle(.secondary)
            case .unknown: Text("Not known whether it was removed").foregroundStyle(ItemTone.attention.ink)
            case .kept(let reason): Text(verbatim: "Kept: " + CopyText.visible(reason)).foregroundStyle(ItemTone.attention.ink)
            }
        }
        .font(.caption.weight(.semibold))
    }

    private func menu(_ copy: WorkCopy, model: CopiesModel, session: Session?) -> some View {
        let ignored = copy.onlyHere.filter { $0.kind == "ignored" }.flatMap(\.names)
        let buildNames = Array(Set(ignored.compactMap(CopiesModel.buildName))).sorted()
        return Menu {
            if copy.removable { Button("Free this copy…") { model.askFree(copy.id) }.disabled(model.busy || store.connection != .connected) }
            if let session { Button("Open agent") { store.open(agent: session.id) } }
            if !copy.project.isEmpty && !buildNames.isEmpty {
                Divider()
                ForEach(buildNames, id: \.self) { name in
                    Button("Count “\(CopyText.visible(name))” as build output here…") { ask(name, project: copy.project) }.disabled(model.busy)
                }
            }
            Divider()
            Button("Copy path") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(copy.path, forType: .string) }
        } label: { Image(systemName: "ellipsis.circle") }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .accessibilityLabel("Actions for \(copy.label)")
    }

    private func ask(_ name: String, project: String) {
        let shown = CopyText.visible(name), folder = CopyText.visible((project as NSString).lastPathComponent)
        question = ConfirmationQuestion(
            title: "Count “\(shown)” as build output in \(folder)?",
            message: "Every ignored file or folder of this name, in every copy of this project, no longer keeps a copy. It is deleted with a freed copy and cannot be brought back.",
            buttons: [ConfirmationButton(title: "Cancel", role: .cancel) {},
                      ConfirmationButton(title: "Count as build output", role: .destructive) { Task { await store.copies.countAsBuild(name, project: project) } }])
    }

    @ViewBuilder private func foot(_ model: CopiesModel, rows: [WorkCopy]) -> some View {
        let removable = model.freeable
        HStack(spacing: 8) {
            if let job = model.job, job.current != nil {
                ProgressView(value: Double(job.done), total: Double(max(job.total, 1))).frame(width: 120)
                Text("\(job.done) of \(job.total)").font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                Spacer(minLength: 8)
                Button(job.stopping ? "Stopping after this copy…" : "Stop") { Task { await model.stop() } }
                    .buttonStyle(QuietButtonStyle()).disabled(job.stopping || store.connection != .connected)
            } else {
                Text("Kept: everything with work that exists only here").font(.caption).foregroundStyle(.secondary)
                Spacer(minLength: 8)
                if model.sending { ProgressView().controlSize(.small) }
                if !removable.isEmpty {
                    Button(CopyFigures.button(removable) + "…") { model.askFree() }
                        .buttonStyle(SignalButtonStyle(compact: true)).disabled(model.busy || store.connection != .connected)
                }
            }
        }
    }

    // MARK: Removed

    private func removed(_ model: CopiesModel) -> some View {
        LazyVStack(alignment: .leading, spacing: 6) {
            ForEach(model.removed) { copy in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: copy.label).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle).help(CopyText.visible(copy.path))
                        Text("removed \(copy.removedAt.formatted(date: .abbreviated, time: .shortened))").font(.caption).foregroundStyle(.secondary)
                        if let problem = model.problems[copy.id] { Text(verbatim: problem).font(.caption).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled) }
                    }
                    Spacer(minLength: 8)
                    if copy.notKnown {
                        Text("Not known yet whether it was removed").font(.caption.weight(.semibold)).foregroundStyle(ItemTone.attention.ink)
                    } else {
                        Button(model.restoring.contains(copy.id) ? "Bringing back…" : "Bring back") { Task { await model.restore(copy.id) } }
                            .buttonStyle(QuietButtonStyle())
                            .disabled(model.restoring.contains(copy.id) || model.job?.current != nil || store.connection != .connected)
                            .help(model.job?.current != nil ? "Possible when the copies are freed" : "Makes the folder again on its branch. Build files are built again.")
                    }
                }
            }
        }
    }

    private func note(_ text: String, icon: String, color: Color) -> some View {
        Label { Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) } icon: { Image(systemName: icon) }
            .font(.callout).foregroundStyle(color)
    }
}

/// Every copy that would go, with its path. The list is the one of the moment the owner asked; when it no longer
/// holds, the new one is shown before anything can be freed.
struct CopiesConfirmationSheet: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.copies
        if let confirmation = model.confirmation {
            let chosen = confirmation.chosen, changed = model.confirmationChanged
            VStack(alignment: .leading, spacing: 10) {
                Text(confirmation.only == nil ? "Free disk space" : "Free this copy").font(.headline)
                Text(confirmation.warning)
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(confirmation.rows) { copy in
                            HStack(alignment: .firstTextBaseline, spacing: 8) {
                                if confirmation.only == nil {
                                    Toggle(copy.label, isOn: Binding(get: { !confirmation.excluded.contains(copy.id) }, set: { _ in model.toggle(copy.id) }))
                                        .toggleStyle(.checkbox).labelsHidden()
                                }
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(verbatim: copy.label).font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                    Text(verbatim: CopyText.visible(copy.path)).font(.caption.monospaced()).foregroundStyle(.secondary)
                                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                                    if copy.kind == .scratch { Text("A scratch folder: it cannot be brought back").font(.caption).foregroundStyle(ItemTone.attention.ink) }
                                    if copy.finishesAgent { Text("Its agent will be finished").font(.caption).foregroundStyle(ItemTone.attention.ink) }
                                }
                                Spacer(minLength: 8)
                                Text(verbatim: copy.sizeText).font(.callout.monospacedDigit())
                            }
                            .opacity(confirmation.excluded.contains(copy.id) ? 0.5 : 1)
                        }
                    }
                    .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: min(CGFloat(confirmation.rows.count) * 62 + 16, 320))
                .background(RoundedRectangle(cornerRadius: 8).fill(.quinary))
                if let finishing = CopyFigures.finishing(chosen) { Text(finishing).font(.callout.weight(.semibold)) }
                if changed {
                    HStack {
                        Label("The list changed while you were looking.", systemImage: "arrow.triangle.2.circlepath").font(.callout).foregroundStyle(ItemTone.attention.ink)
                        Spacer(minLength: 8)
                        Button("Show the new list") { model.showNewList() }.buttonStyle(QuietButtonStyle())
                    }
                }
                HStack {
                    Spacer()
                    Button("Cancel") { model.cancel() }.keyboardShortcut(.cancelAction)
                    // No key of its own: Return must not delete folders.
                    Button(chosen.isEmpty ? "Free" : CopyFigures.button(chosen)) { Task { await model.confirm() } }
                        .buttonStyle(SignalButtonStyle(compact: true))
                        .disabled(chosen.isEmpty || changed || model.busy || store.connection != .connected)
                }
            }
            .padding(16).frame(width: 560)
        }
    }
}

/// On an agent's page, when its copy of the code was freed.
struct CopyRemovedBar: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        if let at = session.copyRemovedAt {
            // Offered as long as Core offers it; a scratch folder cannot be made again.
            let offered = store.copies.supported && session.workspaceKind != .scratch && Date().timeIntervalSince(at) < 7 * 86_400
                && store.copies.removedCopy(of: session)?.notKnown != true
            HStack(spacing: 8) {
                Image(systemName: "trash").foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Its copy was removed on \(at.formatted(date: .abbreviated, time: .omitted))").fontWeight(.semibold)
                    if session.workspaceKind == .scratch { Text("A scratch folder cannot be brought back.").foregroundStyle(.secondary) }
                    if let problem = store.copies.problem(of: session) { Text(verbatim: problem).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled).lineLimit(3) }
                }
                Spacer(minLength: 8)
                if offered {
                    Button(store.copies.isRestoring(session) ? "Bringing back…" : "Bring back") { Task { await store.copies.restoreCopy(of: session) } }
                        .buttonStyle(QuietButtonStyle()).disabled(store.copies.isRestoring(session) || store.connection != .connected)
                }
            }
            .font(.callout)
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(Color.primary.opacity(0.06))
        }
    }
}
