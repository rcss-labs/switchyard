import Foundation

public enum ConfirmationRole: Sendable { case normal, destructive, cancel }

public struct ConfirmationButton {
    public let title: String
    public let role: ConfirmationRole
    public let action: @MainActor () -> Void
    public init(title: String, role: ConfirmationRole = .normal, action: @escaping @MainActor () -> Void) {
        self.title = title; self.role = role; self.action = action
    }
}

public enum ConfirmationResponse: Equatable, Sendable {
    /// The owner pressed this button (or its key: Return, Escape).
    case button(Int)
    /// The question was taken away by code: the agent ended, the view changed, the window closed.
    case closedByCode
}

/// A question with buttons. A button's action runs only when the owner really pressed it, and only once.
/// SwiftUI's confirmationDialog reports a dialog closed from code as a press of its first button; this does not.
@MainActor public final class ConfirmationQuestion {
    public let title: String
    public let message: String
    public let buttons: [ConfirmationButton]
    private var answered = false
    /// Runs instead of a button's action when the question went away without an answer.
    private let onClosed: @MainActor () -> Void
    /// A window shows it. One that is never shown gets no answer from the owner.
    public var isShown = false

    public init(title: String, message: String, buttons: [ConfirmationButton], onClosed: @escaping @MainActor () -> Void = {}) {
        self.title = title; self.message = message; self.buttons = buttons; self.onClosed = onClosed
    }

    public func resolve(_ response: ConfirmationResponse) {
        guard !answered else { return }
        answered = true
        if case .button(let index) = response, buttons.indices.contains(index) { buttons[index].action() } else { onClosed() }
    }
}
