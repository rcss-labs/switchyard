import AppKit
import SwiftUI
import SwitchyardKit

// The reader for big logs (docs/api.md, "Logs"). Every text of a log is shown as text.

struct LogReaderView: View {
    @Environment(AppStore.self) private var store
    @State private var opening = false

    var body: some View {
        let model = store.logReader
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ScrollView(.horizontal) {
                    HStack(spacing: 6) {
                        ForEach(model.listed) { tab in tabButton(tab, model) }
                    }
                }
                .scrollIndicators(.never)
                if model.opening { ProgressView().controlSize(.small) }
                Button("Open a log…") { opening = true }.fixedSize()
            }
            if let tab = model.current {
                LogPage(tab: tab).id(tab.key)
            } else {
                VStack(spacing: 8) {
                    Text("No log is open.").font(.title3.weight(.semibold))
                    Text("Open a file of this computer or of a host, or drop one here. It may be many gigabytes.").foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding([.horizontal, .top], 16)
        .navigationTitle("Logs")
        .dropDestination(for: URL.self) { urls, _ in
            guard let url = urls.first(where: \.isFileURL) else { return false }
            store.openLog(url.path, host: nil)
            return true
        }
        .background(WindowShown { model.setShown($0) })
        .onAppear { model.setShown(true) }
        .onDisappear { model.setShown(false) }
        // Core looks for new lines only while it is asked.
        .task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2))
                await model.poll()
            }
        }
        .sheet(isPresented: $opening) { OpenLogSheet() }
    }

    private func tabButton(_ tab: LogTab, _ model: LogReaderModel) -> some View {
        let name = tab.file.name + (tab.file.host.map { " on \(CopyText.visible($0))" } ?? "")
        return HStack(spacing: 4) {
            Button { model.show(tab) } label: { Text(verbatim: name).lineLimit(1).truncationMode(.middle).frame(maxWidth: 220) }
                .buttonStyle(.plain).help(CopyText.visible(tab.file.path))
                .accessibilityAddTraits(model.current === tab ? .isSelected : [])
            Button { Task { await model.close(tab) } } label: { Image(systemName: "xmark").font(.caption2) }
                .buttonStyle(.plain).accessibilityLabel("Close \(name)")
        }
        .padding(.horizontal, 8).padding(.vertical, 4)
        .background(RoundedRectangle(cornerRadius: 6).fill(Color.primary.opacity(model.current === tab ? 0.12 : 0.04)))
    }
}

private struct LogPage: View {
    @Environment(AppStore.self) private var store
    let tab: LogTab
    @State private var query = LogQuery()
    @State private var time = ""
    @State private var drag: ClosedRange<CGFloat>?

    var body: some View {
        let model = store.logReader
        VStack(alignment: .leading, spacing: 6) {
            status
            if let buckets = tab.filter?.buckets ?? tab.file.buckets, !buckets.counts.isEmpty { histogram(buckets, model) }
            filters(model)
            if let problem = tab.problem { Text(verbatim: CopyText.visible(problem)).font(.callout).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled) }
            LogLinesList(tab: tab, model: model) { copy(model) }
                .background(Color(nsColor: .textBackgroundColor))
            if let clicked = tab.clicked, let line = tab.lines[clicked] { whole(line) }
            actions(model)
        }
        .onAppear { query = tab.query }
        .onChange(of: tab.query) { old, new in query = query.taking(new, since: old) }
    }

    private var status: some View {
        let file = tab.file
        return HStack(spacing: 10) {
            Text(verbatim: CopyText.visible(file.path)).font(.system(size: 11.5, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                .textSelection(.enabled).help(CopyText.visible(file.path))
            Text(verbatim: file.progressWords).font(.caption).foregroundStyle(.secondary).fixedSize()
            Text(verbatim: "\(file.lines.formatted()) lines").font(.caption).foregroundStyle(.secondary).fixedSize()
            if file.state == .reading { ProgressView(value: Double(min(file.readBytes, file.bytes)), total: Double(max(1, file.bytes))).frame(width: 90) }
            if file.growing == true { Text("growing").font(.caption).foregroundStyle(.secondary).fixedSize() }
            ForEach(file.notes ?? [], id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(ItemTone.attention.ink).lineLimit(1).help(CopyText.visible($0)) }
            Spacer(minLength: 0)
        }
    }

    private func histogram(_ buckets: LogBuckets, _ model: LogReaderModel) -> some View {
        let count = buckets.counts.count
        return VStack(spacing: 1) {
            Canvas { context, size in
                let top = CGFloat(max(1, buckets.counts.map { $0.first ?? 0 }.max() ?? 1))
                let wide = size.width / CGFloat(count)
                for (i, slice) in buckets.counts.enumerated() where slice.count >= 3 {
                    func bar(_ n: Int, _ color: Color) {
                        // A single error in millions of lines still shows.
                        let height = n == 0 ? 0 : max(2, CGFloat(n) / top * size.height)
                        context.fill(Path(CGRect(x: CGFloat(i) * wide, y: size.height - height, width: max(1, wide - 1), height: height)), with: .color(color))
                    }
                    bar(slice[0], .secondary.opacity(0.4))
                    bar(slice[1] + slice[2], .orange)
                    bar(slice[1], .red)
                }
                if let drag { context.fill(Path(CGRect(x: drag.lowerBound, y: 0, width: drag.upperBound - drag.lowerBound, height: size.height)), with: .color(.accentColor.opacity(0.25))) }
            }
            .frame(height: 46)
            .overlay {
                GeometryReader { area in
                    let slice = { (x: CGFloat) in min(count - 1, max(0, Int(x / max(1, area.size.width) * CGFloat(count)))) }
                    Color.clear.contentShape(Rectangle())
                        .gesture(DragGesture(minimumDistance: 6)
                            .onChanged { drag = min($0.startLocation.x, $0.location.x)...max($0.startLocation.x, $0.location.x) }
                            .onEnded { _ in
                                guard let drag else { return }
                                self.drag = nil
                                var new = query
                                new.from = buckets.time(of: slice(drag.lowerBound))
                                new.to = buckets.time(of: slice(drag.upperBound) + 1)
                                Task { await model.apply(new, to: tab) }
                            })
                        .onTapGesture { point in Task { await model.jump(to: buckets.time(of: slice(point.x)), in: tab) } }
                }
            }
            HStack {
                Text(verbatim: LogClock.full(buckets.start))
                Spacer()
                Text(verbatim: LogClock.full(buckets.time(of: count)))
            }
            .font(.caption2).foregroundStyle(.secondary)
        }
        .help("Click to go there; drag across to keep only that time")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Lines over time, \(tab.file.name): from \(LogClock.full(buckets.start)) to \(LogClock.full(buckets.time(of: count)))")
    }

    /// One row, or two in a narrow window.
    private func filters(_ model: LogReaderModel) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                searched(model)
                narrowed(model)
                Spacer(minLength: 0)
                moving(model)
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) { searched(model) }
                HStack(spacing: 8) {
                    narrowed(model)
                    Spacer(minLength: 0)
                    moving(model)
                }
            }
        }
    }

    @ViewBuilder private func searched(_ model: LogReaderModel) -> some View {
        TextField(query.pattern ? "Pattern" : "Words", text: $query.text)
            .textFieldStyle(.roundedBorder).frame(minWidth: 140, idealWidth: 160)
            .onSubmit { Task { await model.apply(query, to: tab) } }
        Toggle("pattern", isOn: $query.pattern).toggleStyle(ChoiceToggleStyle()).fixedSize()
            .onChange(of: query.pattern) { if !query.text.isEmpty, query.pattern != tab.query.pattern { Task { await model.apply(query, to: tab) } } }
        ForEach(LogLevel.allCases, id: \.self) { level in
            Toggle(level.title, isOn: Binding(get: { query.levels.contains(level) }, set: { on in
                if on { query.levels.insert(level) } else { query.levels.remove(level) }
                Task { await model.apply(query, to: tab) }
            }))
            .toggleStyle(ChoiceToggleStyle()).fixedSize()
        }
    }

    @ViewBuilder private func narrowed(_ model: LogReaderModel) -> some View {
        if let from = query.from, let to = query.to {
            Button { query.from = nil; query.to = nil; Task { await model.apply(query, to: tab) } } label: {
                Label(tab.spanWords(from, to), systemImage: "xmark")
            }
            .controlSize(.small).fixedSize().accessibilityLabel("Show every time")
        }
        if !tab.query.isEmpty { Button("Clear") { query = LogQuery(); Task { await model.apply(query, to: tab) } }.controlSize(.small).fixedSize() }
        if let words = tab.matchWords { Text(verbatim: words).font(.caption).foregroundStyle(.secondary).lineLimit(1).monospacedDigit() }
    }

    @ViewBuilder private func moving(_ model: LogReaderModel) -> some View {
        TextField("Time or line", text: $time).textFieldStyle(.roundedBorder).frame(width: 110)
            .onSubmit { Task { await model.jump(to: time, in: tab) } }
        Toggle("Follow", isOn: Binding(get: { tab.follow }, set: { model.setFollow($0, of: tab) })).toggleStyle(ChoiceToggleStyle()).fixedSize()
    }

    /// The clicked line in full, with the fields of a JSON line.
    private func whole(_ line: LogLine) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: "Line \(line.n)" + (line.at.map { " · \(LogClock.full($0))" } ?? "") + (line.cutWords.map { " · \($0)" } ?? ""))
                    .font(.caption).foregroundStyle(.secondary)
                // The whole line, wrapped: Core cuts it at 64 KB.
                Text(verbatim: LogLine.shown(String(line.text.prefix(65_536))))
                ForEach((line.fields ?? [:]).keys.sorted(), id: \.self) { key in
                    Text(verbatim: "\(CopyText.visible(key)): \(LogLine.shown(Self.words(line.fields?[key])))")
                }
            }
            .font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(6)
        }
        .frame(height: 110)
        .background(Color.primary.opacity(0.05))
    }

    private static func words(_ value: JSONValue?) -> String {
        if let text = value?.stringValue { return text }
        guard let value, let data = try? JSONEncoder().encode(value) else { return "" }
        return String(decoding: data.prefix(2000), as: UTF8.self)
    }

    private func actions(_ model: LogReaderModel) -> some View {
        let agents = store.sessions.filter { $0.state != .done && $0.state != .failed }
        return HStack(spacing: 10) {
            if let title = model.giveTitle(tab) {
                Menu("\(title) an agent") {
                    ForEach(agents) { agent in Button(CopyText.visible(store.title(for: agent))) { Task { await model.give(tab, to: agent.id) } } }
                }
                .fixedSize().disabled(agents.isEmpty)
            } else {
                Text("Select lines, or filter, to give them to an agent.").font(.caption).foregroundStyle(.secondary)
            }
            if tab.selection != nil { Button("Copy") { copy(model) }.fixedSize() }
            Spacer()
        }
        .padding(.bottom, 10)
    }

    private func copy(_ model: LogReaderModel) {
        Task {
            guard let text = await model.copyText(tab) else { return }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
    }
}

private struct OpenLogSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var host = localHostName
    @State private var path = ""
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Open a log").font(.headline)
            Form {
                Picker("On", selection: $host) {
                    Text("This computer").tag(localHostName)
                    ForEach(store.tunnels.hosts) { Text($0.name).tag($0.name) }
                }
                HStack {
                    TextField("Path", text: $path, prompt: Text("/var/log/app.log"))
                    if host == localHostName {
                        Button("Choose…") {
                            let panel = NSOpenPanel()
                            panel.canChooseDirectories = false
                            panel.showsHiddenFiles = true
                            if panel.runModal() == .OK, let url = panel.url { path = url.path }
                        }
                    }
                }
            }
            if let problem { Text(verbatim: CopyText.visible(problem)).font(.callout).foregroundStyle(ItemTone.bad.ink).fixedSize(horizontal: false, vertical: true) }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Open") {
                    let path = (path.trimmingCharacters(in: .whitespaces) as NSString)
                    let full = host == localHostName ? path.expandingTildeInPath : path as String
                    Task { if let why = await store.logReader.open(full, host: host) { problem = why } else { dismiss() } }
                }
                .keyboardShortcut(.defaultAction).disabled(path.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(18).frame(width: 440)
    }
}
