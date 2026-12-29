import SwiftUI
import SwitchyardKit

/// The bar of a waiting agent, orange or, for a finished turn, teal: all of it is the button that opens the dropdown under it.
struct QuestionBar: View {
    @Environment(AppStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let ask: AgentAsk
    let palette: AskPalette
    @State private var hovered = false

    var body: some View {
        let open = store.questionOpen
        let title = store.onScreenAgent.map { store.barTitle(ask, session: $0) } ?? ask.title
        Button { store.toggleQuestion() } label: {
            HStack(spacing: 8) {
                Image(systemName: ask.kind == .finished ? "checkmark.bubble.fill" : "questionmark.bubble.fill").foregroundStyle(palette.accent)
                Text(verbatim: title).fontWeight(.semibold).lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 8)
                if let place = ask.place { Text(verbatim: place).font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(palette.accentText).fixedSize() }
                HStack(spacing: 4) {
                    Text(open ? "Hide" : ask.kind == .finished ? "Reply" : "Answer")
                    Image(systemName: "chevron.down").font(.system(size: 10, weight: .bold)).rotationEffect(.degrees(open ? 180 : 0))
                }
                .font(.caption.weight(.semibold)).foregroundStyle(palette.accentText).fixedSize()
            }
            .font(.callout)
            .foregroundStyle(palette.text)
            .padding(.horizontal, 12)
            .frame(height: 30)
            .frame(maxWidth: .infinity)
            .background(palette.fill)
            .overlay { if hovered, !open { palette.accent.opacity(0.08) } }
            .overlay(alignment: .leading) { Rectangle().fill(palette.accent).frame(width: 3) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: open)
        .help(title)
        .accessibilityLabel([title, ask.place].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint(open ? "Hides the question" : "Shows the question and the answers")
        .accessibilityValue(open ? "Open" : "Closed")
    }
}

/// The dropdown, hanging from the bar over the terminal: it covers the terminal and never pushes it.
struct QuestionOverlay: View {
    @Environment(AppStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let session: Session

    var body: some View {
        GeometryReader { area in
            ZStack(alignment: .top) {
                if store.questionOpen, let ask = store.ask(for: session.id) {
                    QuestionCard(session: session, ask: ask, maxHeight: (area.size.height * 0.6).rounded(.down))
                        // Another question starts with a clean card.
                        .id("\(session.id)/\(ask.key)")
                        .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
            .frame(width: area.size.width, height: area.size.height, alignment: .top)
            // It comes out from under the bar.
            .clipped()
            .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: store.questionOpen)
        }
    }
}

private enum Spot: Hashable { case field, own(Int), option(Int, Int), button(String) }

/// What differs when the card is a part of the Questions screen and not the dropdown.
struct InlineQuestion {
    /// Counts the presses of T and Tab: the text field takes the keyboard.
    var focusField = 0
    /// Its terminal runs here.
    var answerable = true
    /// Skip is offered for the open question of the screen.
    var skip: (() -> Void)?
    var open: () -> Void
    /// False for a press that was meant for the question before this one.
    var takesPress: () -> Bool = { true }
}

/// The key of a button, drawn on it.
struct KeyHint: View {
    let key: String
    var body: some View {
        Text(verbatim: key).font(.caption.weight(.semibold).monospaced())
            .padding(.horizontal, 4).padding(.vertical, 0.5)
            .background(RoundedRectangle(cornerRadius: 4).fill(.black.opacity(0.16)))
            .fixedSize()
            .accessibilityHidden(true)
    }
}

/// What a waiting agent asks and the ways to answer: the dropdown of the bar, and each card of the Questions screen.
struct QuestionCard: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let session: Session
    let ask: AgentAsk
    let maxHeight: CGFloat
    var inline: InlineQuestion?
    private var palette: AskPalette { .of(session) }
    @FocusState private var focus: Spot?
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @State private var windowBox = WindowBox()

    /// As the screen names its line.
    private var cardId: String { "\(session.id)/\(ask.key)" }
    /// Every card has a Send, and one Command-Return: the card with the keyboard, else the open one.
    private var takesSendShortcut: Bool {
        guard let inline else { return true }
        return store.questions.focusedCard.map { $0 == cardId } ?? (inline.skip != nil)
    }
    private var draft: AnswerDraft { store.questions.draft(session.id, ask.key) }
    private var phase: AnswerPhase { store.questions.phase(session.id, ask.key) }
    private var controls: AnswerControls {
        var terminalOnly = false
        if case .terminalOnly = phase { terminalOnly = true }
        return AnswerControls.of(ask, agent: session.agent, answers: store.agentKinds.answerWay(of: session.agent),
                                 canType: model.terminals.existing(session.id)?.canType ?? false,
                                 terminalOnly: terminalOnly, busy: store.questions.isBusy(session.id) || phase == .sent, draft: draft)
    }

    /// False for a click or key that was meant for the question before this one.
    private var takesPress: Bool { inline?.takesPress() ?? store.questions.accepts(session.id, ask.key) }

    private func change(_ edit: (inout AnswerDraft) -> Void) {
        var new = draft
        edit(&new)
        store.questions.setDraft(new, session.id, ask.key)
    }

    private func send(_ answer: QuestionAnswer) {
        guard takesPress else { return }
        let id = session.id, key = ask.key
        Task { await store.answer(answer, session: id, question: key) }
    }

    var body: some View {
        let controls = controls
        VStack(spacing: 0) {
            if hasContent {
                ScrollView {
                    content(controls)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 14).padding(.top, inline == nil ? 8 : 2).padding(.bottom, inline == nil ? 10 : 8)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                }
                // The end of a message is where it asks.
                .defaultScrollAnchor(ask.kind == .message || ask.kind == .finished ? .bottom : .top)
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: max(0, min(contentHeight, maxHeight - footerHeight)))
                // More below: the answers stay under this line.
                if contentHeight > maxHeight - footerHeight { Rectangle().fill(palette.edge).frame(height: 1) }
            }
            footer(controls)
                .padding(.horizontal, 14).padding(.top, hasContent ? 4 : inline == nil ? 10 : 4).padding(.bottom, 12)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
        }
        .foregroundStyle(palette.text)
        .modifier(CardFrame(card: self))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Question of \(store.title(for: session))")
    }

    /// The dropdown hangs over the terminal and takes the keyboard; a card of the screen does neither.
    private struct CardFrame: ViewModifier {
        let card: QuestionCard
        func body(content: Content) -> some View {
            if let inline = card.inline {
                content.background { WindowFinder(box: card.windowBox) }
                    .onChange(of: inline.focusField) { _, _ in card.focus = card.controls.field == nil ? .own(0) : .field }
                    .onChange(of: card.focus) { _, spot in
                        if spot != nil { card.store.questions.focusedCard = card.cardId }
                        else if card.store.questions.focusedCard == card.cardId { card.store.questions.focusedCard = nil }
                    }
                    .onDisappear { if card.store.questions.focusedCard == card.cardId { card.store.questions.focusedCard = nil } }
            } else {
                content
                    // With the system's "Keyboard navigation", Tab goes through every button of the window row by
                    // row: Shift-Tab from the field reached the panel strip's buttons beside the card, not its own.
                    .focusSection()
                    .background {
                        Rectangle().fill(card.palette.fill)
                            .shadow(color: .black.opacity(0.28), radius: 10, y: 4)
                    }
                    .overlay(alignment: .leading) { Rectangle().fill(card.palette.accent).frame(width: 3) }
                    .overlay(alignment: .bottom) { Rectangle().fill(card.palette.accent).frame(height: 2) }
                    .background { KeyboardHolder(questions: card.store.questions, windowBox: card.windowBox) }
                    .contentShape(Rectangle())
                    // Not the terminal's text cursor, which its view below would ask for.
                    .pointerStyle(.default)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { card.store.questions.dropdownHeight = $0 }
                    .onAppear {
                        guard card.controls.field?.enabled == true else { return }
                        DispatchQueue.main.async { card.focus = .field }
                    }
            }
        }
    }

    // MARK: What is asked

    private var hasContent: Bool {
        ask.text != nil || ask.detail != nil || ask.asker != nil || !ask.questions.isEmpty
    }

    @ViewBuilder private func content(_ controls: AnswerControls) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let asker = ask.asker {
                Label("Asked by the \(asker) subagent", systemImage: "person.2").font(.caption.weight(.semibold)).foregroundStyle(palette.quietText)
            }
            if let text = ask.text { plain(text).font(.callout) }
            if let detail = ask.detail {
                plain(detail).font(.system(.callout, design: .monospaced))
                    .padding(.horizontal, 10).padding(.vertical, 8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 6).fill(palette.box))
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(palette.edge))
            }
            ForEach(Array(ask.questions.enumerated()), id: \.offset) { index, question in
                choice(question, at: index, controls: controls).padding(.top, index == 0 ? 0 : 8)
            }
        }
    }

    /// An agent's words: never Markdown, never a link.
    private func plain(_ text: String) -> some View {
        Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }

    private func choice(_ question: ChoiceQuestion, at index: Int, controls: AnswerControls) -> some View {
        // A card of the screen has one question as its heading already.
        let isHeading = inline != nil && ask.questions.count == 1 && question.question == ask.title
        return VStack(alignment: .leading, spacing: 6) {
            if (!question.header.isEmpty && !isHeading) || question.multi {
                HStack(spacing: 6) {
                    if !question.header.isEmpty, !isHeading { Text(verbatim: question.header).font(.caption.weight(.bold)).foregroundStyle(palette.accentText) }
                    if question.multi { Text("Pick any number").font(.caption).foregroundStyle(palette.quietText) }
                }
            }
            if !isHeading { plain(question.question).font(.callout.weight(.semibold)) }
            ForEach(Array(question.options.enumerated()), id: \.offset) { position, option in
                let picked = draft.picked[index]?.contains(option.label) == true
                let click = {
                    if controls.sendsOnPick { send(.choices([question.question: option.label])) }
                    else if takesPress { change { $0.pick(option.label, question: index, multi: question.multi) } }
                }
                Button(action: click) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        if !controls.sendsOnPick {
                            Image(systemName: question.multi ? (picked ? "checkmark.square.fill" : "square") : (picked ? "largecircle.fill.circle" : "circle"))
                                .foregroundStyle(picked ? palette.accentText : palette.quietText)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: option.label).fontWeight(.semibold)
                            if !option.description.isEmpty { Text(verbatim: option.description).font(.caption).foregroundStyle(palette.quietText) }
                        }
                        Spacer(minLength: 0)
                        if let inline, inline.answerable, inline.skip != nil, index == digitsFor, position < 9 { KeyHint(key: "\(position + 1)") }
                        else if controls.sendsOnPick { Image(systemName: "arrow.right").font(.caption.weight(.bold)).foregroundStyle(palette.accentText) }
                    }
                    .font(.callout)
                    .multilineTextAlignment(.leading)
                }
                .buttonStyle(OptionButtonStyle(picked: picked, palette: palette))
                .keyboardReachable(.option(index, position), focus: $focus, action: click)
                .disabled(!controls.choicesEnabled || inline?.answerable == false)
                .accessibilityLabel(option.description.isEmpty ? option.label : "\(option.label), \(option.description)")
                .accessibilityAddTraits(picked ? .isSelected : [])
            }
            if inline?.answerable != false { field("Or type your own answer…", spot: .own(index), enabled: controls.choicesEnabled,
                  text: Binding(get: { draft.own[index] ?? "" }, set: { text in change { $0.setOwn(text, question: index, multi: question.multi) } }))
                .accessibilityLabel("Your own answer to: \(question.question)") }
        }
    }

    private var digitsFor: Int { ask.questions.indices.first { draft.picked[$0]?.isEmpty != false } ?? 0 }

    // MARK: The answers, which stay in view

    @ViewBuilder private func footer(_ controls: AnswerControls) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            switch phase {
            case .failed(let sentence), .terminalOnly(let sentence): note("exclamationmark.triangle.fill", sentence).foregroundStyle(palette.accentText)
            case .sending: note("paperplane", "Sending…").foregroundStyle(palette.quietText)
            case .sent: note("checkmark", "Sent. Waiting for the agent…").foregroundStyle(palette.quietText)
            // A card of the screen leaves out what needs typing, and says nothing about it.
            case .ready:
                if inline == nil, let reason = controls.reason { note("macwindow.on.rectangle", reason).foregroundStyle(palette.quietText) }
                // Said in every view, a card of the screen too; one line, as the area above the terminal is small.
                if let hint = controls.hint { note("terminal", hint).foregroundStyle(palette.quietText).lineLimit(2) }
            }
            if let inline {
                inlineAnswers(controls, inline)
            } else if let field = controls.field {
                if !controls.buttons.isEmpty { HStack(spacing: 8) { answers(controls) } }
                HStack(alignment: .bottom, spacing: 8) {
                    self.field(field.placeholder, spot: .field, enabled: field.enabled,
                               text: Binding(get: { draft.text }, set: { text in change { $0.text = text } }))
                        .accessibilityLabel(field.placeholder)
                    if let button = controls.send { sendButton(button) }
                }
                HStack { Spacer(minLength: 0); showButton }
            } else {
                // An answer with no field (a permission of an API) is only its buttons.
                if !controls.buttons.isEmpty { HStack(spacing: 8) { answers(controls) } }
                HStack(spacing: 8) {
                    if let button = controls.send { sendButton(button) }
                    Spacer(minLength: 0)
                    showButton
                }
            }
        }
    }

    /// One row where it fits, as drawn: the buttons, Skip and the field.
    @ViewBuilder private func inlineAnswers(_ controls: AnswerControls, _ inline: InlineQuestion) -> some View {
        if !inline.answerable {
            HStack(spacing: 8) {
                answerButton("Open agent", primary: true, spot: .button("open"), action: inline.open)
                skipButton(inline)
                Spacer(minLength: 0)
            }
        } else {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .bottom, spacing: 8) { inlineButtons(controls, inline); inlineField(controls).frame(minWidth: 220) }
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 8) { inlineButtons(controls, inline) }
                    if controls.field != nil, controls.reason == nil { HStack(alignment: .bottom, spacing: 8) { inlineField(controls) } }
                }
            }
        }
    }

    @ViewBuilder private func inlineButtons(_ controls: AnswerControls, _ inline: InlineQuestion) -> some View {
        let yes = controls.buttons.first { $0.answer == .yes(auto: false) }, no = controls.buttons.first { $0.answer == .no }
        ForEach(controls.buttons, id: \.title) { button in
            let key = inline.skip == nil ? nil : button.title == yes?.title ? "Y" : button.title == no?.title ? "N" : nil
            answerButton(button.title, key: key, primary: button.primary, spot: .button(button.title)) { send(button.answer) }
                .disabled(!button.enabled)
        }
        // A plan has no No in the dropdown, and the screen's N needs one.
        if ask.kind == .plan, let yes {
            answerButton("No", key: inline.skip == nil ? nil : "N", primary: false, spot: .button("No")) { send(.no) }.disabled(!yes.enabled)
        }
        if controls.field == nil, let button = controls.send, button.enabled || !controls.sendsOnPick { sendButton(button) }
        skipButton(inline)
        if controls.field == nil { Spacer(minLength: 0) }
    }

    @ViewBuilder private func skipButton(_ inline: InlineQuestion) -> some View {
        if let skip = inline.skip { answerButton("Skip", key: "↓", primary: false, spot: .button("skip"), action: skip) }
    }

    @ViewBuilder private func inlineField(_ controls: AnswerControls) -> some View {
        // Not where the terminal is elsewhere: what is typed there could not be sent.
        if let field = controls.field, controls.reason == nil {
            self.field(field.placeholder, spot: .field, enabled: field.enabled,
                       text: Binding(get: { draft.text }, set: { text in change { $0.text = text } }))
                .accessibilityLabel(field.placeholder)
            if let button = controls.send, !draft.text.isEmpty { sendButton(button) }
        }
    }

    private func note(_ icon: String, _ text: String) -> some View {
        Label(text, systemImage: icon).font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
    }

    private func answers(_ controls: AnswerControls) -> some View {
        ForEach(controls.buttons, id: \.title) { button in
            answerButton(button.title, primary: button.primary, spot: .button(button.title)) { send(button.answer) }
                .disabled(!button.enabled)
        }
    }

    @ViewBuilder private func sendButton(_ button: AnswerControls.Button) -> some View {
        answerButton(button.title, primary: button.primary, spot: .button("send")) { send(button.answer) }
            .keyboardShortcut(takesSendShortcut ? KeyboardShortcut(.return, modifiers: .command) : nil)
            .help(takesSendShortcut ? "Command-Return" : "")
            .disabled(!button.enabled)
    }

    private var showButton: some View {
        let show = { QuestionActions.showInTerminal(session.id, model: model) }
        return Button(action: show) { Label("Show in terminal", systemImage: "terminal") }
            .buttonStyle(OutlineButtonStyle(palette: palette))
            .keyboardReachable(.button("show"), focus: $focus, action: show)
    }

    @ViewBuilder private func answerButton(_ title: String, key: String? = nil, primary: Bool, spot: Spot, action: @escaping () -> Void) -> some View {
        let button = Button(action: action) {
            HStack(spacing: 6) {
                Text(title).fixedSize()
                if let key { KeyHint(key: key) }
            }
        }
        if primary { button.buttonStyle(SignalButtonStyle(compact: true, tint: palette.accent)).keyboardReachable(spot, focus: $focus, action: action) }
        else { button.buttonStyle(OutlineButtonStyle(palette: palette)).keyboardReachable(spot, focus: $focus, action: action) }
    }

    /// Return sends, as in the terminal, and Shift-Return makes a new line. Command-Return sends by the Send button.
    private func returned(_ press: KeyPress, in text: String) -> KeyPress.Result {
        let editor = windowBox.window?.firstResponder as? NSTextView
        // While an input method composes, Return is its own.
        if editor?.hasMarkedText() == true { return .ignored }
        // The keypad's Enter says where it is, and Caps Lock changes nothing.
        let modifiers = press.modifiers.subtracting([.numericPad, .capsLock])
        if modifiers == .shift {
            editor?.insertNewlineIgnoringFieldEditor(nil)
            return .handled
        }
        guard modifiers.isEmpty else { return .ignored }
        // A held key sends once, and an empty field sends nothing and gets no line.
        if press.phase == .down, !plainAnswer(text).isEmpty, let button = controls.send, button.enabled { send(button.answer) }
        return .handled
    }

    private func field(_ placeholder: String, spot: Spot, enabled: Bool, text: Binding<String>) -> some View {
        TextField("", text: text, prompt: Text(placeholder).foregroundStyle(palette.quietText), axis: .vertical)
            .textFieldStyle(.plain)
            .lineLimit(1...4)
            .font(.callout)
            .focused($focus, equals: spot)
            .onKeyPress(keys: [.return, KeyEquivalent("\u{3}")], phases: [.down, .repeat]) { returned($0, in: text.wrappedValue) }
            .padding(.horizontal, 8).padding(.vertical, 5)
            .background(RoundedRectangle(cornerRadius: 6).fill(palette.box))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(focus == spot ? palette.accent : palette.edge, lineWidth: focus == spot ? 2 : 1))
            .opacity(enabled ? 1 : 0.5)
            .disabled(!enabled)
    }
}

private extension View {
    /// Tab reaches it also without the system's keyboard navigation, and Space or Return press it.
    func keyboardReachable(_ spot: Spot, focus: FocusState<Spot?>.Binding, action: @escaping () -> Void) -> some View {
        focusable().focused(focus, equals: spot)
            .onKeyPress(keys: [.space, .return], phases: .down) { press in
                guard press.modifiers.isEmpty else { return .ignored }
                action()
                return .handled
            }
    }
}

/// Every answer but the main one: a button by its edge, never one that warns.
struct OutlineButtonStyle: ButtonStyle {
    let palette: AskPalette
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout.weight(.semibold))
            .foregroundStyle(palette.text)
            .padding(.horizontal, 9).padding(.vertical, 3)
            .background(RoundedRectangle(cornerRadius: 6).fill(palette.box.opacity(configuration.isPressed ? 0.6 : 1)))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(palette.accentText.opacity(0.55)))
            .opacity(isEnabled ? 1 : 0.4)
    }
}

private struct OptionButtonStyle: ButtonStyle {
    let picked: Bool
    let palette: AskPalette
    @Environment(\.isEnabled) private var isEnabled
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 10).padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 6).fill(palette.box.opacity(configuration.isPressed ? 0.6 : 1)))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(picked ? palette.accent : palette.edge, lineWidth: picked ? 2 : 1))
            .contentShape(Rectangle())
            .opacity(isEnabled ? 1 : 0.5)
    }
}

/// The window the card is in, for its field editor.
private final class WindowBox { weak var window: NSWindow? }

/// The window of a card that does not take the keyboard.
private struct WindowFinder: NSViewRepresentable {
    let box: WindowBox
    func makeNSView(context: Context) -> Anchor { Anchor(box: box) }
    func updateNSView(_ view: Anchor, context: Context) {}
    final class Anchor: NSView {
        private let box: WindowBox
        init(box: WindowBox) { self.box = box; super.init(frame: .zero) }
        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() { super.viewDidMoveToWindow(); if let window { box.window = window } }
    }
}

/// Takes the keyboard from the terminal when the dropdown opens, so that Escape and Tab are the dropdown's.
private struct KeyboardHolder: NSViewRepresentable {
    let questions: QuestionsModel
    let windowBox: WindowBox

    func makeNSView(context: Context) -> Holder { Holder(questions: questions, windowBox: windowBox) }
    func updateNSView(_ view: Holder, context: Context) {}

    final class Holder: NSView {
        private let questions: QuestionsModel
        private let windowBox: WindowBox
        init(questions: QuestionsModel, windowBox: WindowBox) { self.questions = questions; self.windowBox = windowBox; super.init(frame: .zero) }
        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
        override var acceptsFirstResponder: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            windowBox.window = window
            questions.keyboardInDropdown = true
            if window.firstResponder is GhosttyTerminalView { window.makeFirstResponder(self) }
        }
    }
}

/// What the dropdown does outside SwiftUI.
@MainActor
enum QuestionActions {
    /// Closes the dropdown and shows the question where the agent printed it: a dialog is at the bottom, a
    /// message's question where its words are.
    static func showInTerminal(_ session: String, model: AppModel) {
        let store = model.store
        let ask = store.ask(for: session)
        store.closeQuestion()
        // The question is the working engine's, also while a paused tab is looked at.
        if let shown = store.session(session) { store.engineSwitch.look(shown, at: shown.agent) }
        // With the terminal elsewhere, the area says so itself.
        guard let terminal = model.terminals.existing(session), terminal.canType else { return }
        terminal.view.window?.makeFirstResponder(terminal.view)
        if let ask, ask.kind == .message, terminal.view.scroll(toTextBeginning: ask.title) { return }
        terminal.view.scrollToBottom()
    }
}
