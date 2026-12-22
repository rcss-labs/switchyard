import SwiftUI
import SwitchyardKit

/// What approving really opens, in full, wherever the approval can be answered.
struct ApprovalWarning: View {
    let text: String
    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill")
            Text(text).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.callout).foregroundStyle(Brand.orangeText)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 6).fill(Brand.signalOrange.opacity(0.12)))
        .accessibilityLabel("Warning: \(text)")
    }
}

/// "It has uncommitted changes", as a warning line.
struct ApprovalDirtyNote: View {
    let text: String
    var body: some View {
        Label { Text(verbatim: text) } icon: { Image(systemName: "exclamationmark.triangle.fill") }.foregroundStyle(Brand.orangeText)
    }
}

/// What "Allow <name> for this session" opens, in full, and whether it has unsaved work. Plain text: the names come from outside.
struct ApprovalFolderNote: View {
    let choices: ApprovalChoices
    /// In the banner's tight stack: no selection, no icon and no forced height (they make the stack report a wrong size),
    /// and the banner puts the uncommitted-changes line beside its buttons.
    var compact = false

    var body: some View {
        if let opens = choices.opens {
            VStack(alignment: .leading, spacing: 2) {
                if compact {
                    Text(verbatim: opens).foregroundStyle(.secondary)
                } else {
                    Label { Text(verbatim: opens).textSelection(.enabled) } icon: { Image(systemName: "folder.badge.plus") }.foregroundStyle(.secondary)
                    if let dirty = choices.dirtyNote { ApprovalDirtyNote(text: dirty) }
                }
            }
            .font(.callout)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
