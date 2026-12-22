import AppKit
import SwiftUI
import SwitchyardKit

/// Shows a `ConfirmationQuestion` as a sheet of its window and reports only what the owner really pressed.
/// SwiftUI's own confirmationDialog is not used: when it is closed from code it runs the first button's action.
@MainActor final class SheetPresenter {
    private var alert: NSAlert?
    private var shown: ConfirmationQuestion?
    private static let closedByCode = NSApplication.ModalResponse(rawValue: -4242)

    /// The sheet currently on screen, for tests that press its buttons the way the owner does.
    static weak var current: NSAlert?

    func present(_ confirmation: ConfirmationQuestion, onEnded: @escaping () -> Void) {
        if shown === confirmation { return }
        closeByCode()
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first(where: { $0.isVisible && $0.toolbar != nil }) else {
            confirmation.resolve(.closedByCode); onEnded(); return
        }
        let alert = NSAlert()
        alert.messageText = confirmation.title
        alert.informativeText = confirmation.message
        for (index, button) in confirmation.buttons.enumerated() {
            let added = alert.addButton(withTitle: button.title)
            if button.role == .destructive { added.hasDestructiveAction = true }
            if button.role == .cancel { added.keyEquivalent = "\u{1b}" }
            if index == 0 && confirmation.buttons.count > 1 && button.role == .cancel { added.keyEquivalent = "\u{1b}" }
        }
        self.alert = alert; shown = confirmation; Self.current = alert
        alert.beginSheetModal(for: window) { [weak self] response in
            MainActor.assumeIsolated {
                let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
                let answer: ConfirmationResponse = response == Self.closedByCode || index < 0 ? .closedByCode : .button(index)
                if self?.shown === confirmation { self?.alert = nil; self?.shown = nil }
                confirmation.resolve(answer)
                // A question taken away by code is no business of the one that replaced it.
                if answer != .closedByCode { onEnded() }
            }
        }
    }

    /// Takes the sheet away without answering it.
    func closeByCode() {
        guard let alert, let window = alert.window.sheetParent else { self.alert = nil; shown = nil; return }
        let confirmation = shown
        self.alert = nil; shown = nil
        window.endSheet(alert.window, returnCode: Self.closedByCode)
        confirmation?.resolve(.closedByCode)
    }
}

private struct ConfirmationHost: ViewModifier {
    let current: ConfirmationQuestion?
    let onEnded: () -> Void
    @State private var presenter = SheetPresenter()

    func body(content: Content) -> some View {
        content
            .task(id: current.map(ObjectIdentifier.init)) {
                if let current { presenter.present(current, onEnded: onEnded) } else { presenter.closeByCode() }
            }
            .onDisappear { presenter.closeByCode() }
    }
}

private struct BoolConfirmation: ViewModifier {
    @Binding var isPresented: Bool
    let make: () -> ConfirmationQuestion
    @State private var current: ConfirmationQuestion?

    func body(content: Content) -> some View {
        content
            .modifier(ConfirmationHost(current: current, onEnded: { current = nil; isPresented = false }))
            .onChange(of: isPresented, initial: true) { _, now in
                if now { if current == nil { current = make() } } else { current = nil }
            }
    }
}

extension View {
    /// A question that runs a button's action only on a real press. `current` is the open question, or nil.
    func confirmation(_ current: ConfirmationQuestion?, onEnded: @escaping () -> Void = {}) -> some View {
        modifier(ConfirmationHost(current: current, onEnded: onEnded))
    }

    /// The same for a question shown while `isPresented` is true. What the buttons act on is fixed when it opens.
    func confirmation(isPresented: Binding<Bool>, title: @autoclosure @escaping () -> String, message: @autoclosure @escaping () -> String = "",
                      buttons: @escaping () -> [ConfirmationButton]) -> some View {
        modifier(BoolConfirmation(isPresented: isPresented, make: { ConfirmationQuestion(title: title(), message: message(), buttons: buttons()) }))
    }
}
