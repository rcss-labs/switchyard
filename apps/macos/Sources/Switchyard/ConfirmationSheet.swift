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

    /// The view that asks. Its question belongs on its own window, not on the key window, which can be the menu bar's.
    weak var view: NSView?

    func present(_ confirmation: ConfirmationQuestion, onEnded: @escaping () -> Void) async {
        if shown === confirmation { return }
        closeByCode()
        if let window = view?.window, window.isMiniaturized { window.deminiaturize(nil) }
        // A window that was just opened for the question takes a moment to appear.
        for _ in 0..<40 where view?.window?.isVisible != true && !Task.isCancelled { try? await Task.sleep(for: .milliseconds(100)) }
        if Task.isCancelled { return }
        guard let window = view?.window, window.isVisible else { confirmation.resolve(.closedByCode); onEnded(); return }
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
        // A window shows one sheet at a time: on a window that has one, this would wait behind it, unseen.
        var target = window
        while let sheet = target.attachedSheet { target = sheet }
        alert.beginSheetModal(for: target) { [weak self] response in
            MainActor.assumeIsolated {
                let index = response.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
                let answer: ConfirmationResponse = response == Self.closedByCode || index < 0 ? .closedByCode : .button(index)
                if self?.shown === confirmation { self?.alert = nil; self?.shown = nil }
                confirmation.resolve(answer)
                // A question taken away by code is no business of the one that replaced it.
                if answer != .closedByCode { onEnded() }
            }
        }
        confirmation.isShown = target.attachedSheet === alert.window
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

/// Tells which view, and so which window, this place is in.
private struct ViewFinder: NSViewRepresentable {
    let found: (NSView) -> Void
    func makeNSView(context: Context) -> NSView { let view = NSView(); found(view); return view }
    func updateNSView(_ view: NSView, context: Context) {}
}

private struct ConfirmationHost: ViewModifier {
    let current: ConfirmationQuestion?
    let onEnded: () -> Void
    @State private var presenter = SheetPresenter()

    func body(content: Content) -> some View {
        content
            .background(ViewFinder { presenter.view = $0 })
            .task(id: current.map(ObjectIdentifier.init)) {
                if let current { await presenter.present(current, onEnded: onEnded) } else { presenter.closeByCode() }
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
                      onClosed: @escaping @MainActor () -> Void = {}, buttons: @escaping () -> [ConfirmationButton]) -> some View {
        modifier(BoolConfirmation(isPresented: isPresented, make: { ConfirmationQuestion(title: title(), message: message(), buttons: buttons(), onClosed: onClosed) }))
    }
}
