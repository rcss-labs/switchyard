import SwiftUI
import SwitchyardKit

/// Brand palette (docs/design.md section 21). Text on Signal Orange is always Carbon Black.
enum Brand {
    static let signalOrange = Color(red: 0xF5 / 255, green: 0x74 / 255, blue: 0)
    static let carbonBlack = Color(red: 0x11 / 255, green: 0x11 / 255, blue: 0x11 / 255)
    static let graphite = Color(red: 0x24 / 255, green: 0x24 / 255, blue: 0x24 / 255)
    static let offWhite = Color(red: 0xFA / 255, green: 0xF9 / 255, blue: 0xF6 / 255)
    /// Orange text: A84F00 on light backgrounds (4.5:1); Signal Orange itself on dark ones.
    static let orangeText = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(srgbRed: 0xF5 / 255, green: 0x74 / 255, blue: 0, alpha: 1)
            : NSColor(srgbRed: 0xA8 / 255, green: 0x4F / 255, blue: 0, alpha: 1)
    })
    static let nsCarbon = NSColor(srgbRed: 0x11 / 255, green: 0x11 / 255, blue: 0x11 / 255, alpha: 1)
    static let nsOffWhite = NSColor(srgbRed: 0xFA / 255, green: 0xF9 / 255, blue: 0xF6 / 255, alpha: 1)
    static let nsOrange = NSColor(srgbRed: 0xF5 / 255, green: 0x74 / 255, blue: 0, alpha: 1)
}

/// Primary action: Signal Orange fill, Carbon Black label.
struct SignalButtonStyle: ButtonStyle {
    var compact = false
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(compact ? .callout.weight(.semibold) : .body.weight(.semibold))
            .foregroundStyle(Brand.carbonBlack)
            .padding(.horizontal, compact ? 9 : 14)
            .padding(.vertical, compact ? 3 : 6)
            .background(RoundedRectangle(cornerRadius: 6).fill(Brand.signalOrange.opacity(configuration.isPressed ? 0.75 : 1)))
            .opacity(isEnabled ? 1 : 0.4)
    }
}

extension SessionState {
    var label: String {
        switch self {
        case .preparing: return "Preparing"
        case .planning: return "Planning"
        case .waitingOnMe: return "Waiting on me"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
    var color: Color {
        switch self {
        case .waitingOnMe: return Brand.signalOrange
        case .running: return .green
        case .preparing, .planning: return .blue
        case .review: return .purple
        case .done: return .secondary
        case .failed: return .red
        }
    }
}

extension WaitingReason {
    var label: String {
        switch self {
        case .planReady: return "Plan ready"
        case .approval: return "Approval needed"
        case .question: return "Has a question"
        case .credentialsUnavailable: return "Credentials unavailable"
        }
    }
}

extension AgentKind {
    var label: String { self == .claude ? "Claude Code" : "Codex" }
}

extension Capability {
    var label: String {
        switch self {
        case .workspaceFiles: return "Workspace files"
        case .localCommands: return "Local commands"
        case .filesOutsideWorkspace: return "Files outside workspace"
        case .gitPushOwnBranch: return "Git push, own branch"
        case .openDraftPr: return "Open draft PR"
        case .markPrReady: return "Mark PR ready"
        case .pushProtectedOrMerge: return "Push protected branch / merge"
        case .awsRead: return "AWS read"
        case .awsWriteNonprod: return "AWS write, non-prod"
        case .awsWriteProd: return "AWS write, prod"
        case .terraformPlan: return "Terraform plan"
        case .terraformApply: return "Terraform apply"
        case .useCredentialHelpers: return "Use credential helpers"
        case .readRawSecrets: return "Read raw secrets"
        case .writeBackComments: return "Write back comments"
        case .networkOutsideAllowlist: return "Network outside allowlist"
        case .installSystemPackages: return "Install system packages"
        }
    }
}

extension RuleMode { var label: String { rawValue.capitalized } }
extension SourceKind {
    var label: String { self == .github ? "GitHub" : rawValue.capitalized }
    var symbol: String {
        switch self {
        case .jira: return "ticket"
        case .github: return "arrow.triangle.pull"
        case .slack: return "number"
        }
    }
}
extension ApprovalDecision {
    var label: String {
        switch self {
        case .once: return "Allowed once"
        case .session: return "Allowed for this agent"
        case .always: return "Always allowed"
        case .deny: return "Denied"
        }
    }
}

struct StateChip: View {
    let session: Session
    var body: some View {
        let waiting = session.state == .waitingOnMe
        HStack(spacing: 4) {
            if !waiting { Circle().fill(session.state.color).frame(width: 6, height: 6) }
            Text(waiting ? (session.waitingReason?.label ?? "Waiting on me") : session.state.label)
        }
        .font(.caption.weight(.semibold))
        .foregroundStyle(waiting ? Brand.carbonBlack : .primary)
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(Capsule().fill(waiting ? Brand.signalOrange : session.state.color.opacity(0.16)))
        .accessibilityLabel("State: \(session.state.label)")
    }
}

struct Badge: View {
    let text: String
    var systemImage: String?
    var body: some View {
        HStack(spacing: 3) {
            if let systemImage { Image(systemName: systemImage) }
            Text(text)
        }
        .font(.caption)
        .padding(.horizontal, 6).padding(.vertical, 1.5)
        .background(RoundedRectangle(cornerRadius: 4).fill(.quaternary))
    }
}

struct CountBadge: View {
    let count: Int
    var highlighted = false
    var body: some View {
        Text("\(count)")
            .font(.caption.weight(.semibold).monospacedDigit())
            .foregroundStyle(highlighted ? Brand.carbonBlack : .secondary)
            .padding(.horizontal, 6).padding(.vertical, 1)
            .background(Capsule().fill(highlighted ? AnyShapeStyle(Brand.signalOrange) : AnyShapeStyle(.quaternary)))
    }
}

extension Date {
    var relative: String { formatted(.relative(presentation: .named, unitsStyle: .abbreviated)) }
}

func formatTokens(_ n: UInt64) -> String {
    n >= 1_000_000 ? String(format: "%.1fM", Double(n) / 1e6) : n >= 1000 ? String(format: "%.1fk", Double(n) / 1e3) : "\(n)"
}
func formatCost(_ usd: Double) -> String { usd.formatted(.currency(code: "USD").precision(.fractionLength(2))) }

/// Cost for display. Models without a known price count as zero in the total, so say so instead of showing a misleading figure.
func costText(_ usage: UsageSummary) -> String {
    let unpriced = usage.unpricedModels
    if unpriced.isEmpty { return formatCost(usage.total.estimatedCostUsd) }
    let names = unpriced.joined(separator: ", ")
    return usage.total.estimatedCostUsd > 0
        ? "\(formatCost(usage.total.estimatedCostUsd)) + cost unknown for \(names)"
        : "cost unknown for \(names)"
}
