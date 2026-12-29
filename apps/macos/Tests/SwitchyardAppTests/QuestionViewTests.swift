import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The orange dropdown over the terminal, in the real window, with real events through this process's own queue.
@MainActor @Suite(.serialized) struct QuestionViewTests {
    @MainActor private struct Shown {
        let model: AppModel
        let window: NSWindow
        let terminal: GhosttyTerminalView
        let server: FakeCoreServer
        var store: AppStore { model.store }
        var frame: NSRect { terminal.convert(terminal.bounds, to: nil) }

        func hitsTerminal(_ y: CGFloat) -> Bool {
            let content = window.contentView!
            let point = NSPoint(x: frame.midX, y: y)
            return content.hitTest(content.superview!.convert(point, from: nil))?.isDescendant(of: terminal) ?? false
        }

        func settle() async throws { try await Task.sleep(for: .milliseconds(500)) }

        func send(_ event: NSEvent) async throws {
            NSApp.sendEvent(event)
            try await settle()
        }

        func click(_ point: NSPoint) async throws {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                try await send(try #require(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                              windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
            }
        }

        /// Monitors see it first. The rest is what AppKit does for the key window, which a window outside the
        /// screens of a background process never is.
        func key(_ characters: String, code: UInt16, _ flags: NSEvent.ModifierFlags = []) async throws {
            let event = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                                         windowNumber: window.windowNumber, context: nil, characters: characters,
                                                         charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
            if flags.contains(.command) { #expect(window.performKeyEquivalent(with: event), "a button takes it") }
            else { window.sendEvent(event) }
            try await settle()
        }

        func escape() async throws {
            try await send(try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                         windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                                                         charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))
        }

        func open(_ question: Question) async throws {
            server.state.ask("s1", question)
            #expect(await waitUntil { store.session("s1")?.question?.id == question.id })
            try await settle()
            store.toggleQuestion()
            try await settle()
        }
    }

    private let permission = Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "Lists the files", detail: "ls -la", yesNo: true)
    private let message = Question(id: "m1", kind: .message, title: "Should I apply it?", text: "Should I apply it?", yesNo: true)

    private func withTerminal(_ prepare: (FakeCoreState) -> Void = { _ in }, _ body: (Shown) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-question-\(getpid()).sock")
        server.state.enableDirectTerminals()
        prepare(server.state)
        try server.start(); defer { server.stop() }
        let yard = NSTemporaryDirectory() + "sy-question-yard-\(getpid())"
        // Like a CLI: bracketed paste, and it shows each line it gets.
        try "#!/bin/sh\nprintf '\\033[?2004h'\necho ready\nwhile read -r line; do echo \"got <$line>\"; done\n".write(toFile: yard, atomically: true, encoding: .utf8)
        chmod(yard, 0o755)
        defer { try? FileManager.default.removeItem(atPath: yard) }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoQuestionNotifier())
        let registry = TerminalRegistry()
        registry.locateYard = { yard }
        registry.clientId = "c"
        let model = AppModel(store: store, terminals: registry)
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: RootView().environment(store).environment(model))
        window.setContentSize(NSSize(width: 1300, height: 800))
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        do {
            store.open(agent: "s1")
            model.terminals.start("s1")
            let terminal = try #require(model.terminals.existing("s1")).view
            for _ in 0..<100 where window.firstResponder !== terminal { try await Task.sleep(for: .milliseconds(50)) }
            // The bar takes its row of the window before the terminal is measured.
            server.state.ask("s1", permission)
            try await Task.sleep(for: .milliseconds(700))
            try await body(Shown(model: model, window: window, terminal: terminal, server: server))
        } catch { await registry.endAll(); throw error }
        await registry.endAll()
    }

    /// The dialog's Return did not send what stands in the line.
    @Test func aReturnIntoADialogDoesNotEmptyTheLine() async throws {
        try await withTerminal { shown in
            #expect(shown.window.firstResponder === shown.terminal)
            try await shown.key("h", code: 4)
            try await shown.key("\r", code: 36)
            #expect(!shown.terminal.lineClear)
            shown.server.state.finishTurn("s1", saying: "Done.")
            #expect(await waitUntil { shown.store.session("s1")?.question == nil })
            try await shown.settle()
            try await shown.key("\r", code: 36)
            #expect(shown.terminal.lineClear)
        }
    }

    private func field(_ text: String, in view: NSView) -> NSTextView? {
        if let found = view as? NSTextView, found.string == text { return found }
        return view.subviews.lazy.compactMap { field(text, in: $0) }.first
    }

    /// Words go on being typed where they were: never into the agent's terminal, where Return sends them.
    @Test func aBarThatChangesOrEndsKeepsTheKeyboardOutOfTheTerminal() async throws {
        let circles = Circles(since: Date(timeIntervalSinceNow: -600), tries: 6)
        try await withTerminal({ $0.circlesEnabled = true; $0.setCircles(circles, on: "s1") }) { shown in
            shown.store.tells.set("x", for: "circles:s1")
            try await shown.settle()
            let words = try #require(field("x", in: shown.window.contentView!))
            #expect(shown.window.makeFirstResponder(words))
            var session = try #require(shown.store.session("s1"))
            // Taller.
            session.circles?.sample = "port 8080 already in use\nand again"
            shown.server.broadcast(.sessionChanged(session))
            try await shown.settle()
            #expect(shown.window.firstResponder === words)
            session.circles = nil
            shown.server.broadcast(.sessionChanged(session))
            try await shown.settle()
            #expect(shown.window.firstResponder === words)
            // Everything is erased, to write it anew.
            words.selectAll(nil)
            words.deleteBackward(nil)
            try await shown.settle()
            shown.server.broadcast(.sessionChanged(session))
            try await shown.settle()
            #expect(shown.window.firstResponder === words)
        }
    }

    @Test func aFieldOfACardStaysWhileItsWordsAreWrittenAnew() async throws {
        let card = Collision(id: "c1", project: "/infra", path: "a.rs", lines: .collide,
                             sides: [CollisionSide("s3", name: "Other"), CollisionSide("s1", name: "This")], second: "s1")
        try await withTerminal({ $0.collisionsEnabled = true; $0.collisionCards = [card] }) { shown in
            #expect(await waitUntil { !shown.store.collisions.cards.isEmpty })
            shown.store.tells.set("x", for: card.tellKey)
            try await shown.settle()
            let words = try #require(field("x", in: shown.window.contentView!))
            #expect(shown.window.makeFirstResponder(words))
            words.selectAll(nil)
            words.deleteBackward(nil)
            try await shown.settle()
            #expect(shown.window.firstResponder === words)
        }
    }

    @Test func theDropdownCoversTheTerminalAndNeverResizesIt() async throws {
        try await withTerminal { shown in
            let frame = shown.frame, grid = shown.terminal.grid
            #expect(frame.height > 500, "the terminal is shown: \(frame)")
            #expect(shown.hitsTerminal(frame.maxY - 20))
            try await shown.open(permission)
            #expect(shown.store.questionOpen)
            #expect(shown.frame == frame && shown.terminal.grid == grid)
            #expect(!shown.hitsTerminal(frame.maxY - 20), "it covers the top")
            #expect(shown.hitsTerminal(frame.minY + 20), "and leaves the bottom")
            // As long as it may be: still at most 60 % of the area.
            var long = permission
            long.id = "p2"
            long.detail = String(repeating: "aws s3 sync ./build s3://bucket --delete && ", count: 300)
            try await shown.open(long)
            #expect(shown.store.questionOpen)
            #expect(shown.frame == frame && shown.terminal.grid == grid)
            #expect(!shown.hitsTerminal(frame.maxY - frame.height * 0.45))
            #expect(shown.hitsTerminal(frame.maxY - frame.height * 0.65))
            shown.store.closeQuestion()
            try await shown.settle()
            #expect(shown.frame == frame && shown.terminal.grid == grid && shown.hitsTerminal(frame.maxY - 20))
        }
    }

    @Test func escapeAndAClickOnTheTerminalCloseIt() async throws {
        try await withTerminal { shown in
            try await shown.open(permission)
            #expect(shown.window.firstResponder !== shown.terminal, "the keyboard is in the dropdown")
            try await shown.escape()
            #expect(!shown.store.questionOpen)
            #expect(shown.window.firstResponder === shown.terminal)
            shown.store.toggleQuestion()
            try await shown.settle()
            try await shown.click(NSPoint(x: shown.frame.midX, y: shown.frame.minY + 30))
            #expect(!shown.store.questionOpen)
            #expect(shown.window.firstResponder === shown.terminal)
        }
    }

    /// The Questions screen, with real keys: a letter answers the open question and a held one never the next.
    @Test func onTheQuestionsScreenALetterAnswersAndAHeldKeyDoesNot() async throws {
        try await withTerminal { shown in
            shown.server.state.ask("s1", permission, then: [message])
            #expect(await waitUntil { shown.store.session("s1")?.question?.id == "p1" })
            shown.store.route = .questions
            try await shown.settle()
            func press(_ letter: String, repeated: Bool = false) async throws {
                try await shown.send(try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                                   windowNumber: shown.window.windowNumber, context: nil, characters: letter,
                                                                   charactersIgnoringModifiers: letter, isARepeat: repeated, keyCode: letter == "y" ? 16 : 45)))
            }
            try await press("y")
            #expect(await waitUntil { shown.store.session("s1")?.question?.id == "m1" }, "\(shown.server.state.answers)")
            try await shown.settle()
            try await press("y", repeated: true)
            #expect(shown.server.state.answers.map(\.question) == ["p1"])
            try await press("n")
            #expect(await waitUntil { shown.server.state.answers.map(\.question) == ["p1", "m1"] })
        }
    }

    /// The owner types into a question's field on the Questions screen and it ends: the rest of the sentence
    /// neither answers the question that took its place nor gets into its field.
    @Test func theRestOfASentenceDoesNothingToTheNextQuestionOfTheScreen() async throws {
        try await withTerminal { shown in
            shown.server.state.ask("s1", message)
            #expect(await waitUntil { shown.store.session("s1")?.question?.id == "m1" })
            shown.store.route = .questions
            try await shown.settle()
            func event(_ characters: String, code: UInt16, _ flags: NSEvent.ModifierFlags = []) throws -> NSEvent {
                try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                              windowNumber: shown.window.windowNumber, context: nil, characters: characters,
                                              charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
            }
            func press(_ characters: String, code: UInt16) async throws { try await shown.send(try event(characters, code: code)) }
            try await press("t", code: 17)
            try #require(shown.window.firstResponder is NSTextView, "T goes into the field")
            try await press("o", code: 31)
            var next = permission; next.id = "p2"
            shown.server.state.ask("s1", next)
            #expect(await waitUntil { shown.store.session("s1")?.question?.id == "p2" })
            try await shown.settle()
            try #require(!(shown.window.firstResponder is NSTextView))
            try await press("t", code: 17)
            #expect(!(shown.window.firstResponder is NSTextView), "T is a letter of the sentence")
            try await press("a", code: 0)
            try await press("b", code: 11)
            // More than two seconds after the last letter in the field, less after the last one outside it.
            try await press("y", code: 16)
            #expect(shown.server.state.answers.isEmpty, "\(shown.server.state.answers)")
            var draft = AnswerDraft(); draft.text = "for the next"
            shown.store.questions.setDraft(draft, "s1", "p2")
            try await shown.settle()
            // The monitor takes it, so the card's button never sees it.
            let send = try event("\r", code: 36, .command)
            NSApp.sendEvent(send)
            #expect(shown.store.questions.typedAt == send.timestamp)
            try await Task.sleep(for: .milliseconds(2100))
            try await press("y", code: 16)
            #expect(await waitUntil { shown.server.state.answers.map(\.question) == ["p2"] }, "\(shown.server.state.answers)")
        }
    }

    /// Two cards of the Questions screen have something to send: Command-Return is the one's in whose field the
    /// keyboard is, and else the open one's.
    @Test func commandReturnSendsOnlyTheCardThatHasTheKeyboard() async throws {
        try await withTerminal { shown in
            shown.server.state.finishTurn("s3", saying: "Done.")
            shown.model.terminals.start("s3")
            #expect(await waitUntil { shown.store.session("s3")?.isFinishedTurn == true && shown.model.terminals.existing("s3")?.canType == true })
            shown.store.finishedTurnsShown = true
            shown.store.route = .questions
            try await shown.settle()
            var draft = AnswerDraft()
            draft.text = "for the open one"
            shown.store.questions.setDraft(draft, "s1", "p1")
            draft.text = "for the finished one"
            shown.store.questions.setDraft(draft, "s3", "finished")
            try await shown.settle()
            var fields: [NSTextField] = []
            func walk(_ view: NSView) { if let f = view as? NSTextField, f.isEditable { fields.append(f) }; view.subviews.forEach(walk) }
            walk(shown.window.contentView!)
            fields.sort { $0.convert($0.bounds, to: nil).maxY > $1.convert($1.bounds, to: nil).maxY }
            try #require(fields.count == 2)
            shown.window.makeFirstResponder(fields[1])
            try await shown.settle()
            try await shown.key("\r", code: 36, .command)
            #expect(await waitUntil { !shown.server.state.answers.isEmpty }, "nothing sent")
            #expect(shown.server.state.answers.map(\.session) == ["s3"], "\(shown.server.state.answers)")
            #expect(shown.store.questions.draft("s1", "p1").text == "for the open one")
            shown.window.makeFirstResponder(nil)
            try await Task.sleep(for: .milliseconds(2100))
            try await shown.key("\r", code: 36, .command)
            #expect(await waitUntil { shown.server.state.answers.map(\.session) == ["s3", "s1"] }, "\(shown.server.state.answers)")
        }
    }

    @Test func commandReturnSendsWhatIsInTheFieldIntoTheTerminal() async throws {
        try await withTerminal { shown in
            try await shown.open(message)
            #expect(shown.window.firstResponder is NSTextView, "the field has the keyboard: \(String(describing: shown.window.firstResponder))")
            (shown.window.firstResponder as? NSTextView)?.insertText("only to dev", replacementRange: NSRange(location: NSNotFound, length: 0))
            try await shown.settle()
            #expect(shown.store.questions.draft("s1", "m1").text == "only to dev")
            try await shown.key("\r", code: 36, .command)
            #expect(await waitUntil { shown.terminal.screenText.contains("got <only to dev>") }, "\(shown.terminal.screenText)")
            #expect(shown.server.state.answers.last?.answer == ["text": "only to dev"])
            #expect(!shown.store.questionOpen)
        }
    }

    private func type(_ text: String, _ shown: Shown) async throws {
        let editor = try #require(shown.window.firstResponder as? NSTextView, "no field has the keyboard")
        editor.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        try await shown.settle()
    }

    @Test func returnSendsAndShiftReturnMakesANewLine() async throws {
        try await withTerminal { shown in
            try await shown.open(message)
            try await type("only to dev", shown)
            try await shown.key("\r", code: 36, .shift)
            #expect(shown.server.state.answers.isEmpty)
            try await type("and staging", shown)
            #expect(shown.store.questions.draft("s1", "m1").text == "only to dev\nand staging")
            try await shown.key("\r", code: 36)
            #expect(await waitUntil { shown.server.state.answers.last?.answer == ["text": "only to dev\nand staging"] }, "\(shown.server.state.answers)")
        }
    }

    @Test func returnSendsNothingFromAnEmptyFieldOrWhileAnInputMethodComposes() async throws {
        try await withTerminal { shown in
            try await shown.open(message)
            try await shown.key("\r", code: 36)
            #expect(shown.server.state.answers.isEmpty && shown.store.questionOpen)
            #expect(shown.store.questions.draft("s1", "m1").text.isEmpty, "and adds no line")
            try await type("ni", shown)
            let editor = try #require(shown.window.firstResponder as? NSTextView)
            editor.setMarkedText("hao", selectedRange: NSRange(location: 3, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
            #expect(editor.hasMarkedText())
            try await shown.key("\r", code: 36)
            #expect(shown.server.state.answers.isEmpty, "the Return is the input method's")
        }
    }

    @Test func returnInAnOwnAnswerSendsOnlyWhenEveryQuestionHasOne() async throws {
        try await withTerminal { shown in
            let region = ChoiceQuestion(question: "Which region?", header: "", options: [.init(label: "eu-west-1")])
            let name = ChoiceQuestion(question: "Which name?", header: "", options: [.init(label: "dev")])
            try await shown.open(Question(id: "c2", kind: .choice, title: region.question, text: region.question, questions: [region, name]))
            var fields: [NSTextField] = []
            func walk(_ view: NSView) { if let f = view as? NSTextField, f.isEditable { fields.append(f) }; view.subviews.forEach(walk) }
            walk(shown.window.contentView!)
            fields.sort { $0.convert($0.bounds, to: nil).maxY > $1.convert($1.bounds, to: nil).maxY }
            try #require(fields.count == 2)
            shown.window.makeFirstResponder(fields[0])
            try await shown.settle()
            try await type("us-east-1", shown)
            try await shown.key("\r", code: 36)
            #expect(shown.server.state.answers.isEmpty && shown.store.questionOpen)
            shown.window.makeFirstResponder(fields[1])
            try await shown.settle()
            try await type("staging", shown)
            try await shown.key("\r", code: 36)
            #expect(await waitUntil { shown.server.state.answers.last?.answer == ["choices": ["Which region?": "us-east-1", "Which name?": "staging"]] },
                    "\(shown.server.state.answers)")
        }
    }

    @Test func returnInAnEmptyOwnAnswerSendsNothingEvenWhenEveryQuestionHasOne() async throws {
        try await withTerminal { shown in
            let region = ChoiceQuestion(question: "Which region?", header: "", options: [.init(label: "eu-west-1")])
            let name = ChoiceQuestion(question: "Which name?", header: "", options: [.init(label: "dev")])
            try await shown.open(Question(id: "c3", kind: .choice, title: region.question, text: region.question, questions: [region, name]))
            var draft = AnswerDraft()
            draft.pick("eu-west-1", question: 0, multi: false)
            draft.pick("dev", question: 1, multi: false)
            shown.store.questions.setDraft(draft, "s1", "c3")
            try await shown.settle()
            var fields: [NSTextField] = []
            func walk(_ view: NSView) { if let f = view as? NSTextField, f.isEditable { fields.append(f) }; view.subviews.forEach(walk) }
            walk(shown.window.contentView!)
            shown.window.makeFirstResponder(try #require(fields.first))
            try await shown.settle()
            #expect(shown.window.firstResponder is NSTextView)
            try await shown.key("\r", code: 36)
            #expect(shown.server.state.answers.isEmpty && shown.store.questionOpen, "\(shown.server.state.answers)")
        }
    }

    /// The owner is in the middle of a sentence: the rest of it must not reach a dialog in the terminal.
    @Test(arguments: [true, false]) func aDropdownThatClosesByItselfLeavesTheKeyboardNowhere(barStays: Bool) async throws {
        try await withTerminal { shown in
            try await shown.open(permission)
            try await type("no, use", shown)
            // Answered elsewhere.
            if barStays { shown.server.state.finishTurn("s1", saying: "Done.") }
            else { var session = try #require(shown.store.session("s1")); session.state = .running; session.question = nil; session.waitingReason = nil; shown.server.state.upsert(session) }
            #expect(await waitUntil { !shown.store.questionOpen })
            try await shown.settle()
            #expect(shown.window.firstResponder !== shown.terminal, "\(String(describing: shown.window.firstResponder))")
            for (characters, code) in [("y", UInt16(16)), (" ", 49), ("\r", 36)] { try await shown.key(characters, code: code) }
            #expect(!shown.store.questionOpen && shown.server.state.answers.isEmpty, "\(shown.server.state.answers)")
            #expect(!shown.terminal.screenText.contains("got <"), "\(shown.terminal.screenText)")
            // A click gives it the keyboard again.
            // Its own mouse handler, as for any click on it: a window that is not key gets no first click.
            shown.terminal.mouseDown(with: try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: NSPoint(x: shown.frame.midX, y: shown.frame.minY + 30),
                                                                         modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                                         windowNumber: shown.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
            #expect(shown.window.firstResponder === shown.terminal)
        }
    }

    @Test func theLastAnswerGivesTheTerminalTheKeyboard() async throws {
        try await withTerminal { shown in
            try await shown.open(permission)
            try await shown.key("\u{19}", code: 48, .shift)
            try await shown.key(" ", code: 49)
            // Closing alone would also be what a press outside the dropdown does.
            #expect(await waitUntil { shown.server.state.answers.last?.answer == ["no": [:]] }, "\(shown.server.state.answers)")
            #expect(await waitUntil { !shown.store.questionOpen })
            try await shown.settle()
            #expect(shown.window.firstResponder === shown.terminal, "\(String(describing: shown.window.firstResponder))")
        }
    }

    /// With the system's "Keyboard navigation", as on the CI machine, Tab also stops at every other button of the window.
    @Test func tabReachesTheButtonsAndSpacePressesThem() async throws {
        try await withTerminal { shown in
            try await shown.open(permission)
            // Back from the field: the button before it.
            try await shown.key("\u{19}", code: 48, .shift)
            try await shown.key(" ", code: 49)
            #expect(await waitUntil { shown.server.state.answers.last?.answer == ["no": [:]] }, "\(shown.server.state.answers) \(String(describing: shown.window.firstResponder))")
        }
    }

    @Test func theNextQuestionIgnoresAHeldReturnAndAQuickPress() async throws {
        try await withTerminal { shown in
            var first = permission, second = permission
            first.count = 2; second.id = "p2"; second.count = 2; second.position = 2
            shown.server.state.ask("s1", first, then: [second])
            #expect(await waitUntil { shown.store.session("s1")?.question?.count == 2 })
            shown.store.toggleQuestion()
            try await shown.settle()
            await shown.store.answer(.yes(auto: false), session: "s1", question: shown.store.ask(for: "s1")?.key ?? "")
            #expect(await waitUntil { shown.store.session("s1")?.question?.id == "p2" })
            var draft = AnswerDraft(); draft.text = "for the second"
            shown.store.questions.setDraft(draft, "s1", "p2")
            try await Task.sleep(for: .milliseconds(100))
            // The new card's field takes the keyboard after 80 to 150 ms on the CI machine, well within the half
            // second in which the card takes nothing.
            #expect(await waitUntil { shown.window.firstResponder is NSTextView })
            func commandReturn(repeated: Bool) throws {
                func event() throws -> NSEvent {
                    try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command, timestamp: ProcessInfo.processInfo.systemUptime,
                                                  windowNumber: shown.window.windowNumber, context: nil, characters: "\r",
                                                  charactersIgnoringModifiers: "\r", isARepeat: repeated, keyCode: 36))
                }
                // The monitors see it, then the button.
                NSApp.sendEvent(try event())
                _ = shown.window.performKeyEquivalent(with: try event())
            }
            try commandReturn(repeated: false)
            // Return alone is no earlier.
            let editor = try #require(shown.window.firstResponder as? NSTextView)
            editor.window?.sendEvent(try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                                  windowNumber: shown.window.windowNumber, context: nil, characters: "\r",
                                                                  charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36)))
            try await shown.settle()
            #expect(shown.server.state.answers.count == 1, "too soon")
            try commandReturn(repeated: true)
            try await shown.settle()
            #expect(shown.server.state.answers.count == 1, "a key that is held")
            #expect(shown.store.questions.draft("s1", "p2").text == "for the second")
            try commandReturn(repeated: false)
            #expect(await waitUntil { shown.server.state.answers.count == 2 })
            #expect(shown.server.state.answers.last?.question == "p2")
        }
    }

    @Test func cmdKIsNotTheTerminalsAndEscapeGivesTheKeyboardBack() async throws {
        try await withTerminal { shown in
            shown.window.makeFirstResponder(shown.terminal)
            let commandK = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command, timestamp: ProcessInfo.processInfo.systemUptime,
                                                        windowNumber: shown.window.windowNumber, context: nil, characters: "k",
                                                        charactersIgnoringModifiers: "k", isARepeat: false, keyCode: 40))
            // Left to the menu, whose entry opens the field.
            #expect(!shown.window.performKeyEquivalent(with: commandK))
            shown.store.jumpShown = true
            try await shown.settle()
            #expect((shown.window.firstResponder as? NSTextView)?.isFieldEditor == true)
            try await shown.key("z", code: 6)
            #expect((shown.window.firstResponder as? NSTextView)?.string == "z")
            try await shown.key("\u{1b}", code: 53)
            #expect(!shown.store.jumpShown && shown.window.firstResponder === shown.terminal)
        }
    }

    @Test func theOwnersAnswerInTheTerminalIsTold() async throws {
        try await withTerminal { shown in
            shown.window.makeFirstResponder(shown.terminal)
            try await shown.key("1", code: 18)
            #expect(await waitUntil { shown.server.state.answers == [FakeAnswer(session: "s1", question: "p1", answer: ["in_terminal": [:]])] })
        }
    }

    @Test func showInTerminalScrollsToTheQuestionAndGivesTheKeyboard() async throws {
        try await withTerminal { shown in
            // The question, then more than a screen of other output.
            shown.terminal.pasteAnswer("Should I apply it?\n")
            shown.terminal.press(.enter)
            for i in 0..<80 { shown.terminal.pasteAnswer("line \(i)"); shown.terminal.press(.enter) }
            #expect(await waitUntil { shown.terminal.screenText.contains("got <line 79>") })
            try await shown.open(message)
            #expect(!shown.terminal.screenText.contains("Should I apply it?"))
            QuestionActions.showInTerminal("s1", model: shown.model)
            try await shown.settle()
            #expect(!shown.store.questionOpen)
            #expect(shown.terminal.screenText.contains("Should I apply it?"), "\(shown.terminal.screenText)")
            #expect(shown.window.firstResponder === shown.terminal)
        }
    }
}

private struct NoQuestionNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }

@MainActor
private func waitUntil(_ condition: @MainActor () -> Bool) async -> Bool {
    for _ in 0..<100 {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(50))
    }
    return condition()
}
