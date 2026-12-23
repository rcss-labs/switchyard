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

/// Suggested repositories that are not saved ones, which the repository field still has to be able to show.
func unsavedSuggestions(_ suggested: [RepoCandidate], saved: [RepoConfig]) -> [RepoCandidate] {
    let savedPaths: Set<String> = Set(saved.map { $0.path })
    return suggested.filter { !savedPaths.contains($0.path) }
}
