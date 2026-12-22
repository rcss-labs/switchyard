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

/// What "Allow <name> for this session" opens: the path as Core shows it, what access means, what a special folder is,
/// whether it has unsaved work, and who else has it open. Plain text: all of it comes from outside.
struct ApprovalFolderNote: View {
    let choices: ApprovalChoices
    /// In the banner's tight stack: no selection, no icon and no forced height (they make the stack report a wrong size),
    /// and a long path is shortened in the middle after three lines (the Approvals tab shows all of it).
    var compact = false

    var body: some View {
        if let path = choices.pathLine {
            VStack(alignment: .leading, spacing: 2) {
                if compact {
                    Text(verbatim: path).font(.system(.callout, design: .monospaced)).lineLimit(3).truncationMode(.middle)
                } else {
                    Label { Text(verbatim: path).font(.system(.callout, design: .monospaced)).textSelection(.enabled) }
                        icon: { Image(systemName: "folder.badge.plus") }
                }
                if let access = choices.accessText { Text(verbatim: access).foregroundStyle(.secondary) }
                if let about = choices.aboutText { Text(verbatim: about) }
                if let dirty = choices.dirtyNote { ApprovalDirtyNote(text: dirty) }
                if let others = choices.otherAgentsNote { Text(verbatim: others).foregroundStyle(.secondary) }
            }
            .font(.callout)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
        }
    }
}
