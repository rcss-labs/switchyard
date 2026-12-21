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
