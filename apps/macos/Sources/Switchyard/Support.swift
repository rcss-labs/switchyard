import SwiftUI
import SwitchyardKit

/// Loads something from Core for a screen and shows loading, error (with retry) and content.
struct Remote<Value: Sendable, Content: View>: View {
    let id: AnyHashable
    let load: @Sendable () async throws -> Value
    @ViewBuilder let content: (Value) -> Content
    @State private var phase: Phase = .loading
    private enum Phase { case loading, loaded(Value), failed(String) }

    var body: some View {
        Group {
            switch phase {
            case .loading: ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            case .loaded(let v): content(v)
            case .failed(let m):
                ContentUnavailableView {
                    Label("Could not load", systemImage: "exclamationmark.triangle")
                } description: { Text(m) } actions: {
                    Button("Try again") { Task { await reload() } }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: id) { await reload() }
    }

    private func reload() async {
        do { phase = .loaded(try await load()) }
        catch { phase = .failed(error.localizedDescription) }
    }
}

/// A block-level Markdown renderer for briefs, plans and rule files: headings, lists, quotes,
/// fenced code and paragraphs, with inline formatting.
struct MarkdownView: View {
    let text: String
    /// Off for text that came from outside (release notes): links are shown as plain text.
    var allowLinks = true

    private enum Block: Identifiable {
        case heading(Int, String), bullet(String), numbered(String, String), code(String), quote(String), paragraph(String), rule
        var id: UUID { UUID() }
    }

    private var blocks: [Block] {
        var result: [Block] = []
        var code: [String]? = nil
        var paragraph: [String] = []
        func flush() { if !paragraph.isEmpty { result.append(.paragraph(paragraph.joined(separator: " "))); paragraph = [] } }
        for raw in text.components(separatedBy: "\n") {
            if raw.hasPrefix("```") {
                if let c = code { result.append(.code(c.joined(separator: "\n"))); code = nil } else { flush(); code = [] }
                continue
            }
            if code != nil { code?.append(raw); continue }
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { flush() }
            else if line.hasPrefix("#") {
                flush()
                let level = line.prefix { $0 == "#" }.count
                result.append(.heading(min(level, 4), String(line.dropFirst(level)).trimmingCharacters(in: .whitespaces)))
            } else if line.hasPrefix("- ") || line.hasPrefix("* ") { flush(); result.append(.bullet(String(line.dropFirst(2)))) }
            else if let dot = line.firstIndex(of: "."), dot != line.startIndex, line[..<dot].allSatisfy(\.isNumber), line[line.index(after: dot)...].hasPrefix(" ") {
                flush(); result.append(.numbered(String(line[..<dot]), String(line[line.index(after: dot)...]).trimmingCharacters(in: .whitespaces)))
            } else if line.hasPrefix(">") { flush(); result.append(.quote(String(line.dropFirst()).trimmingCharacters(in: .whitespaces))) }
            else if line == "---" { flush(); result.append(.rule) }
            else { paragraph.append(line) }
        }
        flush()
        if let c = code { result.append(.code(c.joined(separator: "\n"))) }
        return result
    }

    private func inline(_ s: String) -> Text {
        if var a = try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
            // Ticket text, briefs and file contents come from outside: only links that pass the same check as every other link stay.
            for run in a.runs {
                guard let link = run.link else { continue }
                if !allowLinks || ExternalLinks.safeURL(link.absoluteString) == nil { a[run.range].link = nil }
            }
            return Text(a)
        }
        return Text(s)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(blocks) { block in
                switch block {
                case .heading(let level, let t):
                    inline(t).font(level == 1 ? .title2.bold() : level == 2 ? .title3.bold() : .headline).padding(.top, level <= 2 ? 6 : 2)
                case .bullet(let t): HStack(alignment: .firstTextBaseline, spacing: 6) { Text("•"); inline(t) }
                case .numbered(let n, let t): HStack(alignment: .firstTextBaseline, spacing: 6) { Text("\(n).").monospacedDigit(); inline(t) }
                case .code(let c):
                    Text(c).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                        .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
                case .quote(let t): inline(t).foregroundStyle(.secondary).padding(.leading, 8).overlay(alignment: .leading) { Rectangle().fill(.secondary).frame(width: 2) }
                case .paragraph(let t): inline(t)
                case .rule: Divider()
                }
            }
        }
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct EmptyState: View {
    let title: String
    let symbol: String
    var message: String?
    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: { if let message { Text(message) } }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

func pickFolder(message: String) -> String? {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.canCreateDirectories = true
    panel.message = message
    return panel.runModal() == .OK ? panel.url?.path : nil
}

/// Picks a program file. Hidden folders such as ~/.local/bin are shown, and a symlink is kept as chosen:
/// ~/.local/bin/claude points to a new file with each update, so its target must not be stored.
func pickProgram(message: String) -> String? {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.showsHiddenFiles = true
    panel.resolvesAliases = false
    panel.message = message
    let local = NSHomeDirectory() + "/.local/bin"
    if FileManager.default.fileExists(atPath: local) { panel.directoryURL = URL(fileURLWithPath: local) }
    return panel.runModal() == .OK ? panel.url?.path : nil
}
