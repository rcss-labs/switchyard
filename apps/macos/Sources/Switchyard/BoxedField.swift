import AppKit
import SwiftUI

/// A field that looks like one: its label above, a bordered box over the full width, the text from the left,
/// and what was wrong with it directly underneath. Shared by the connector form and the credential editor.
struct BoxedField<Key: Hashable, Footer: View>: View {
    let label: String
    @Binding var value: String
    var prompt = ""
    let key: Key
    let focus: FocusState<Key?>.Binding
    /// Set for a secret: the text is hidden until "Show".
    var revealed: Binding<Bool>?
    var showDisabled = false
    var error: String?
    var monospaced = false
    @ViewBuilder var footer: Footer
    @State private var text = ""
    @State private var anchor = WindowReader.Ref()
    @Environment(\.isEnabled) private var enabled

    private var hidden: Bool { revealed?.wrappedValue == false }
    private var focused: Bool { focus.wrappedValue == key }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.callout.weight(.medium)).accessibilityHidden(true)
            HStack(spacing: 8) {
                box
                if let revealed {
                    Button(revealed.wrappedValue ? "Hide" : "Show") {
                        revealed.wrappedValue.toggle()
                        Task { await takeKeyboard() }
                    }
                    .accessibilityLabel("\(revealed.wrappedValue ? "Hide" : "Show") the \(label.lowercased())")
                    .disabled(text.isEmpty || showDisabled)
                }
            }
            if let error { ProblemLine(text: error) }
            footer
        }
        // The field keeps its own text: a value that is changed on the way in (white space out of a token, the host
        // of an address) is given back to it.
        .onAppear { text = value }
        .onChange(of: text) { _, new in
            value = new
            if text != value { text = value }
        }
        .onChange(of: value) { _, new in if text != new { text = new } }
        .onDisappear { text = "" }
    }

    private var box: some View {
        Group {
            // `focused` on the field itself: put on a view around it, the keyboard cannot be given to it from code.
            if hidden {
                SecureField(label, text: $text, prompt: Text(prompt)).focused(focus, equals: key)
            } else {
                // A shown key has lines.
                TextField(label, text: $text, prompt: Text(prompt), axis: text.contains("\n") ? .vertical : .horizontal)
                    .lineLimit(1...8).focused(focus, equals: key)
            }
        }
        .textFieldStyle(.plain).labelsHidden()
        .font(monospaced && !text.isEmpty && !hidden ? .system(.body, design: .monospaced) : .body)
        .padding(.horizontal, 8).padding(.vertical, 6)
        .background {
            RoundedRectangle(cornerRadius: 6).fill(Color(nsColor: .textBackgroundColor))
                .onTapGesture { focus.wrappedValue = key }
        }
        .overlay {
            RoundedRectangle(cornerRadius: 6).strokeBorder(error == nil ? Brand.fieldEdge : Brand.problemInk, lineWidth: error == nil ? 1 : 2)
        }
        .overlay {
            if focused { RoundedRectangle(cornerRadius: 9).stroke(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 3).padding(-3) }
        }
        .background(WindowReader(ref: anchor))
        .opacity(enabled ? 1 : 0.55)
    }

    /// Back into the field after it was swapped for the hidden or the shown one, with the cursor at the end: a field
    /// that only gets the keyboard has its text selected, and the next key would replace a whole token.
    private func takeKeyboard() async {
        focus.wrappedValue = key
        try? await Task.sleep(for: .milliseconds(50))
        guard let anchor = anchor.view, let content = anchor.window?.contentView else { return }
        let box = anchor.convert(anchor.bounds, to: nil)
        func find(_ view: NSView) -> NSTextField? {
            if let field = view as? NSTextField, field.isEditable {
                let frame = field.convert(field.bounds, to: nil)
                return box.contains(NSPoint(x: frame.midX, y: frame.midY)) ? field : nil
            }
            return view.subviews.lazy.compactMap(find).first
        }
        guard let field = find(content) else { return }
        field.selectText(nil)
        if let editor = field.currentEditor() { editor.selectedRange = NSRange(location: (editor.string as NSString).length, length: 0) }
    }
}

extension BoxedField where Footer == EmptyView {
    init(label: String, value: Binding<String>, prompt: String = "", key: Key, focus: FocusState<Key?>.Binding,
         revealed: Binding<Bool>? = nil, error: String? = nil, monospaced: Bool = false) {
        self.init(label: label, value: value, prompt: prompt, key: key, focus: focus, revealed: revealed, error: error, monospaced: monospaced) {}
    }
}

/// The window a view is in, for what AppKit can do and SwiftUI cannot (selecting a field's text).
struct WindowReader: NSViewRepresentable {
    final class Ref { weak var view: NSView? }
    let ref: Ref

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        ref.view = view
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}
}
