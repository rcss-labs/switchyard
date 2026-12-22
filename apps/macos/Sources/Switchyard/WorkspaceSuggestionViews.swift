import SwiftUI
import SwitchyardKit

/// Under the repository field: still looking, why this repository, "not sure", or one quiet problem line. All of it is plain text.
struct SuggestionNotes: View {
    let suggester: WorkspaceSuggester

    var body: some View {
        if suggester.isLooking {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(verbatim: "Finding the right repository…")
            }
            .font(.caption).foregroundStyle(.secondary)
        } else if let reason = suggester.reason {
            Label { Text(verbatim: reason) } icon: { Image(systemName: "sparkles") }
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } else if let hint = suggester.notSureHint {
            Label { Text(verbatim: hint) } icon: { Image(systemName: "questionmark.circle") }
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } else if let problem = suggester.problemLine {
            Text(verbatim: problem).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// "Also allow changes in": the suggested other repositories (unticked) and folders added by hand. Nothing of it is shown
/// for another computer, where no folder can be opened yet.
struct AlsoAllowFolders: View {
    let suggester: WorkspaceSuggester
    let main: String?
    let host: String

    var body: some View {
        if WorkspaceSuggester.canNameFolders(on: host) { rows }
    }

    @ViewBuilder private var rows: some View {
        LabeledContent("Also allow changes in") {
            Button("Add folder…") {
                if let p = pickFolder(message: "Choose another folder the agent may change") { suggester.addFolder(p) }
            }.controlSize(.small)
        }
        ForEach(suggester.alsoOptions(main: main), id: \.path) { option in
            Toggle(isOn: Binding(get: { suggester.isTicked(option) }, set: { suggester.setTicked(option, $0) })) {
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: option.name)
                    Text(verbatim: option.path).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
            }
        }
        ForEach(suggester.addedFolders(on: host), id: \.self) { folder in
            HStack {
                Image(systemName: "folder").foregroundStyle(.secondary)
                Text(verbatim: folder).font(.system(.callout, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                Spacer()
                Button { suggester.removeFolder(folder, on: host) } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain).foregroundStyle(.secondary).help("Remove this folder").accessibilityLabel("Remove \(folder)")
            }
        }
    }
}

/// Suggested repositories that are not saved ones, which the repository field still has to be able to show.
func unsavedSuggestions(_ suggested: [RepoCandidate], saved: [RepoConfig]) -> [RepoCandidate] {
    let savedPaths: Set<String> = Set(saved.map { $0.path })
    return suggested.filter { !savedPaths.contains($0.path) }
}
