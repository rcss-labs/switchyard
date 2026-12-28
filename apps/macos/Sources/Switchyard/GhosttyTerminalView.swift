import AppKit
import Carbon
import GhosttyKit
import SwitchyardKit

/// One terminal drawn by Ghostty, looking like Terminal.app. The program and its screen live as long
/// as the view, whether or not it is in a window; it draws only while it can be seen.
///
/// The keyboard and input method handling follows Ghostty's own Mac app (MIT, see its licence).
final class GhosttyTerminalView: NSView {
    /// The program ended by itself, with this status.
    var onExit: ((Int32) -> Void)?
    /// Whether dropped or pasted files can be given to this agent, and what to do with them.
    var takesFiles: (() -> Bool)?
    var onFiles: ((PasteContent) -> Void)?
    /// What Ghostty was last told about this view being on screen.
    private(set) var isDrawing = false
    private(set) var look: TerminalLook?
    var pointer = GHOSTTY_MOUSE_SHAPE_TEXT { didSet { if pointer != oldValue { window?.invalidateCursorRects(for: self) } } }

    private var surface: ghostty_surface_t?
    private var lookScale = 0.0
    private var leader: pid_t?
    private var hasExited = false
    private var leftovers: Task<Void, Never>?
    private var markedText = ""
    /// Text the input system produced during the current key press; nil outside of one.
    private var typedText: [String]?
    /// A Command key press that was offered to the menus and not taken.
    private var offeredToMenus: TimeInterval?

    override init(frame: NSRect) {
        super.init(frame: frame)
        setAccessibilityElement(true)
        setAccessibilityRole(.textArea)
        setAccessibilityLabel("Agent terminal")
        registerForDraggedTypes(NSPasteboard.agentDragTypes)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .inVisibleRect, .activeAlways], owner: self))
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(windowVisibilityChanged), name: NSWindow.didChangeOcclusionStateNotification, object: nil)
        center.addObserver(self, selector: #selector(windowScreenChanged), name: NSWindow.didChangeScreenNotification, object: nil)
        // The owner may have been to Terminal's settings.
        center.addObserver(self, selector: #selector(appActivated), name: NSApplication.didBecomeActiveNotification, object: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    // AppKit releases views on the main thread.
    deinit { MainActor.assumeIsolated { close() } }

    // MARK: Program

    /// Starts a program in an unused terminal. Returns false when Ghostty could not make one.
    func start(_ program: TerminalProgram) -> Bool {
        close()
        inputAt = nil
        lineClear = true
        endsInBackslash = false
        startedAt = nil
        guard let app = GhosttyRuntime.shared.app else { return false }
        var config = ghostty_surface_config_new()
        config.userdata = Unmanaged.passUnretained(self).toOpaque()
        config.platform_tag = GHOSTTY_PLATFORM_MACOS
        config.platform = ghostty_platform_u(macos: ghostty_platform_macos_s(nsview: Unmanaged.passUnretained(self).toOpaque()))
        config.scale_factor = scale
        config.wait_after_command = true

        let command = strdup(program.shellCommand), folder = program.folder.flatMap { strdup($0) }
        var variables = program.environment.map { ghostty_env_var_s(key: strdup($0.key), value: strdup($0.value)) }
        // Ghostty copies them all.
        defer {
            free(command)
            free(folder)
            for variable in variables { free(UnsafeMutablePointer(mutating: variable.key)); free(UnsafeMutablePointer(mutating: variable.value)) }
        }
        config.command = UnsafePointer(command)
        config.working_directory = UnsafePointer(folder)
        surface = variables.withUnsafeMutableBufferPointer { buffer in
            config.env_vars = buffer.baseAddress
            config.env_var_count = buffer.count
            return ghostty_surface_new(app, &config)
        }
        guard let surface else { return false }
        startedAt = Date()
        look = nil
        updateLook()
        ghostty_surface_set_focus(surface, window?.firstResponder === self)
        // A new terminal takes itself for visible until told otherwise.
        isDrawing = true
        updateDisplay()
        updateVisibility()
        return true
    }

    /// The program's process, which leads the terminal's session; nil when there is none.
    var processId: pid_t? {
        if let leader { return leader }
        guard let surface, !hasExited else { return nil }
        let foreground = pid_t(truncatingIfNeeded: ghostty_surface_foreground_pid(surface))
        let session = foreground > 1 ? getsid(foreground) : 0
        // Until the new process has a session of its own it is in the app's.
        guard session > 1, session != getsid(0) else { return nil }
        leader = session
        return session
    }

    /// Ends the program the way closing a Terminal window does (SIGHUP), by force after `limit`, and
    /// frees the terminal. Nothing it started in this terminal is left running.
    func end(limit: Duration = TerminalProcesses.stopLimit) async {
        // A program that was started just now has no process id yet.
        for _ in 0..<50 where surface != nil && !hasExited && processId == nil { try? await Task.sleep(for: .milliseconds(20)) }
        if let leader { await TerminalProcesses.end(session: leader, limit: limit) }
        await leftovers?.value
        close()
    }

    /// Frees the terminal. Ghostty waits here for a program that still runs, so `end` comes first.
    private func close() {
        guard let surface else { return }
        self.surface = nil
        leader = nil
        hasExited = false
        isDrawing = false
        ghostty_surface_free(surface)
        // Its last messages go now, while Ghostty knows of no terminal at its address. A new one can get
        // the same address, and would be told that its program has ended.
        if let app = GhosttyRuntime.shared.app { ghostty_app_tick(app) }
    }

    func programExited(_ status: Int32) {
        // What it left behind goes now: later its process id can belong to another program.
        if let leader = processId { leftovers = Task { await TerminalProcesses.end(session: leader, limit: .seconds(1)) } }
        hasExited = true
        leader = nil
        onExit?(status)
    }

    /// The visible screen as plain text.
    var screenText: String { text(GHOSTTY_POINT_VIEWPORT, rows: nil) }

    /// What the program shows now, wherever the owner has scrolled to.
    var activeScreen: String { text(GHOSTTY_POINT_ACTIVE, rows: nil) }

    /// The screen (`VIEWPORT`), the program's own (`ACTIVE`) or all of it with the scrollback (`SCREEN`), or the first `rows` rows of the screen.
    private func text(_ tag: ghostty_point_tag_e, rows: Int?) -> String {
        guard let surface else { return "" }
        func corner(_ coordinate: ghostty_point_coord_e, x: UInt32 = 0, y: UInt32 = 0) -> ghostty_point_s { ghostty_point_s(tag: tag, coord: coordinate, x: x, y: y) }
        // A column past the end is the last one.
        let last = rows.map { corner(GHOSTTY_POINT_COORD_EXACT, x: .max, y: UInt32(max(0, $0 - 1))) } ?? corner(GHOSTTY_POINT_COORD_BOTTOM_RIGHT)
        let all = ghostty_selection_s(top_left: corner(GHOSTTY_POINT_COORD_TOP_LEFT), bottom_right: last, rectangle: false)
        var text = ghostty_text_s()
        guard ghostty_surface_read_text(surface, all, &text) else { return "" }
        defer { ghostty_surface_free_text(surface, &text) }
        return Self.string(text)
    }

    var selectedText: String? {
        guard let surface, ghostty_surface_has_selection(surface) else { return nil }
        var text = ghostty_text_s()
        guard ghostty_surface_read_selection(surface, &text) else { return nil }
        defer { ghostty_surface_free_text(surface, &text) }
        let string = Self.string(text)
        return string.isEmpty ? nil : string
    }

    private static func string(_ text: ghostty_text_s) -> String {
        text.text.map { String(decoding: UnsafeRawBufferPointer(start: $0, count: Int(text.text_len)), as: UTF8.self) } ?? ""
    }

    /// Size in characters, and of one character in pixels.
    var grid: (columns: Int, rows: Int, cell: CGSize) {
        guard let surface else { return (0, 0, .zero) }
        let size = ghostty_surface_size(surface)
        return (Int(size.columns), Int(size.rows), CGSize(width: Int(size.cell_width_px), height: Int(size.cell_height_px)))
    }

    // MARK: Answering from the orange bar

    /// The owner pressed a key that answers a CLI's dialog: Enter, `y` or a digit. Not for what `press` types.
    var onAnswerKey: (() -> Void)?
    /// Whether a key that went down, or that repeats, goes to the program.
    var passesKey: ((_ isRepeat: Bool) -> Bool)?

    /// When something last went into the program's prompt line: a key or a paste of the owner, or a paste of the
    /// app. nil: nothing since the program started. What a limit reset types would send such words along.
    private(set) var inputAt: Date?
    /// Nothing stands in the prompt line: the last that went there was a Return, or nothing did.
    private(set) var lineClear = true
    private(set) var startedAt: Date?
    /// What went into the line last ends in a backslash: Return then makes a new line.
    private var endsInBackslash = false
    /// A dialog of the agent is open, which a Return answers. Set by the app.
    var dialogOpen: (() -> Bool)?
    /// There are lines above the screen; Ghostty says so.
    var hasHistory = false

    /// There is a program that takes input.
    var canType: Bool { surface != nil && !hasExited }

    /// Types one key of an answer, as pressing and releasing it does.
    func press(_ key: TerminalKey, intoDialog: Bool = true) {
        guard let surface else { return }
        // Outside a dialog Return sends what stands in the line, and `y` stays there.
        if !intoDialog, key == .enter { lineClear = !endsInBackslash }
        if !intoDialog, key == .y { wentIntoLine("y") }
        var input = ghostty_input_key_s()
        input.keycode = UInt32(key == .y ? kVK_ANSI_Y : key == .escape ? kVK_Escape : kVK_Return)
        input.unshifted_codepoint = key == .y ? 0x79 : key == .escape ? 0x1B : 0x0D
        input.action = GHOSTTY_ACTION_PRESS
        if key == .y { "y".withCString { input.text = $0; _ = ghostty_surface_key(surface, input) } }
        else { _ = ghostty_surface_key(surface, input) }
        input.text = nil
        input.action = GHOSTTY_ACTION_RELEASE
        _ = ghostty_surface_key(surface, input)
    }

    /// Pastes, bracketed when the program asks for that: a line break in the text then does not send it.
    func pasteAnswer(_ text: String) {
        guard let surface else { return }
        wentIntoLine(text)
        text.withCString { ghostty_surface_text(surface, $0, UInt(text.utf8.count)) }
    }

    private func wentIntoLine(_ text: String = "") {
        inputAt = Date()
        lineClear = false
        endsInBackslash = text.hasSuffix("\\")
    }

    func scrollToBottom() { scroll(toRow: Int(UInt32.max)) }

    /// Shows the line where `needle` begins, the last time it is in the scrollback, with a line above it.
    /// False when it is not found; the terminal is then at its bottom.
    @discardableResult
    func scroll(toTextBeginning needle: String) -> Bool {
        guard surface != nil else { return false }
        // Rows deep in the scrollback cannot be read by their number (Ghostty clamps it to the screen's height),
        // so each is brought on screen to be read. All of it happens before the next frame.
        let row = ScrollbackSearch.row(of: needle, in: text(GHOSTTY_POINT_SCREEN, rows: nil), height: grid.rows) { top, rows in
            scroll(toRow: top)
            return text(GHOSTTY_POINT_VIEWPORT, rows: rows)
        }
        guard let row else { return false }
        scroll(toRow: row == ScrollbackSearch.bottom ? row : max(0, row - 1))
        return true
    }

    private func scroll(toRow row: Int) { run("scroll_to_row:\(row)") }

    /// Sends text as if it was typed, not pasted.
    func type(_ text: String) {
        wentIntoLine(text)
        sendKey(GHOSTTY_ACTION_PRESS, text: text)
    }

    // MARK: Look, size and visibility

    private var scale: Double { Double(window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2) }

    /// Takes Terminal.app's look for the current appearance and display, when it is another one.
    private func updateLook() {
        guard let surface else { return }
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let new = TerminalLook.current(dark: dark), newScale = scale
        guard new != look || newScale != lookScale, let config = GhosttyRuntime.config(new, scale: newScale) else { return }
        look = new
        lookScale = newScale
        ghostty_surface_set_color_scheme(surface, dark ? GHOSTTY_COLOR_SCHEME_DARK : GHOSTTY_COLOR_SCHEME_LIGHT)
        ghostty_surface_set_content_scale(surface, newScale, newScale)
        ghostty_surface_update_config(surface, config)
        ghostty_config_free(config)
        updateSize()
    }

    private func updateSize() {
        guard let surface else { return }
        let size = CGSize(width: bounds.width * scale, height: bounds.height * scale)
        // A view on its way to a new place can have no size for a moment; the program should not hear of it.
        guard size.width >= 1, size.height >= 1 else { return }
        ghostty_surface_set_content_scale(surface, scale, scale)
        ghostty_surface_set_size(surface, UInt32(size.width), UInt32(size.height))
    }

    private func updateDisplay() {
        guard let surface, let window else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contentsScale = window.backingScaleFactor
        CATransaction.commit()
        updateLook()
        updateSize()
        let number = window.screen?.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
        if let number { ghostty_surface_set_display_id(surface, number.uint32Value) }
    }

    private func updateVisibility() {
        // The pictures of the snapshot mode are taken also while other windows cover this one.
        let visible = (window?.occlusionState.contains(.visible) == true || (window != nil && Snapshotter.directory != nil)) && !isHiddenOrHasHiddenAncestor
        guard let surface, visible != isDrawing else { return }
        isDrawing = visible
        ghostty_surface_set_occlusion(surface, visible)
    }

    @objc private func windowVisibilityChanged(_ notification: Notification) {
        if notification.object as? NSWindow === window { updateVisibility() }
    }

    @objc private func windowScreenChanged(_ notification: Notification) {
        if notification.object as? NSWindow === window { updateDisplay() }
    }

    @objc private func appActivated(_ notification: Notification) { updateLook() }

    override func viewDidChangeEffectiveAppearance() { super.viewDidChangeEffectiveAppearance(); updateLook() }

    override func setFrameSize(_ size: NSSize) {
        let changed = size != frame.size
        super.setFrameSize(size)
        if changed { updateSize() }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        updateDisplay()
        updateVisibility()
    }

    override func viewDidChangeBackingProperties() { super.viewDidChangeBackingProperties(); updateDisplay() }
    override func viewDidHide() { super.viewDidHide(); updateVisibility() }
    override func viewDidUnhide() { super.viewDidUnhide(); updateVisibility() }

    // MARK: Focus

    override var acceptsFirstResponder: Bool { true }

    override func becomeFirstResponder() -> Bool {
        if let surface { ghostty_surface_set_focus(surface, true) }
        return super.becomeFirstResponder()
    }

    override func resignFirstResponder() -> Bool {
        if let surface { ghostty_surface_set_focus(surface, false) }
        return super.resignFirstResponder()
    }

    // MARK: Mouse

    override func resetCursorRects() {
        let cursor: NSCursor = switch pointer {
        case GHOSTTY_MOUSE_SHAPE_TEXT: .iBeam
        case GHOSTTY_MOUSE_SHAPE_POINTER: .pointingHand
        case GHOSTTY_MOUSE_SHAPE_CROSSHAIR: .crosshair
        default: .arrow
        }
        addCursorRect(bounds, cursor: cursor)
    }

    private func moveMouse(_ event: NSEvent) {
        guard let surface else { return }
        let point = convert(event.locationInWindow, from: nil)
        ghostty_surface_mouse_pos(surface, point.x, bounds.height - point.y, Self.modifiers(event.modifierFlags))
    }

    @discardableResult
    private func pressMouse(_ state: ghostty_input_mouse_state_e, _ button: ghostty_input_mouse_button_e, _ event: NSEvent) -> Bool {
        guard let surface else { return false }
        moveMouse(event)
        return ghostty_surface_mouse_button(surface, state, button, Self.modifiers(event.modifierFlags))
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        pressMouse(GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_LEFT, event)
    }
    override func mouseUp(with event: NSEvent) {
        pressMouse(GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_LEFT, event)
    }
    override func rightMouseDown(with event: NSEvent) {
        if !pressMouse(GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_RIGHT, event) { super.rightMouseDown(with: event) }
    }
    override func rightMouseUp(with event: NSEvent) {
        if !pressMouse(GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_RIGHT, event) { super.rightMouseUp(with: event) }
    }
    override func otherMouseDown(with event: NSEvent) { if event.buttonNumber == 2 { pressMouse(GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_MIDDLE, event) } }
    override func otherMouseUp(with event: NSEvent) { if event.buttonNumber == 2 { pressMouse(GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_MIDDLE, event) } }
    override func mouseMoved(with event: NSEvent) { moveMouse(event) }
    override func mouseDragged(with event: NSEvent) { moveMouse(event) }
    override func rightMouseDragged(with event: NSEvent) { moveMouse(event) }
    override func otherMouseDragged(with event: NSEvent) { moveMouse(event) }
    override func mouseEntered(with event: NSEvent) { moveMouse(event) }
    override func mouseExited(with event: NSEvent) {
        // A drag goes on outside the view. Otherwise a negative position says the mouse is gone.
        guard let surface, NSEvent.pressedMouseButtons == 0 else { return }
        ghostty_surface_mouse_pos(surface, -1, -1, Self.modifiers(event.modifierFlags))
    }

    override func scrollWheel(with event: NSEvent) {
        guard let surface else { return }
        // Bit 0 says that the distance is in points; the next three are the momentum phase.
        let precise = event.hasPreciseScrollingDeltas, factor = precise ? scale : 1
        let momentum: Int32 = switch event.momentumPhase {
        case .began: 1
        case .stationary: 2
        case .changed: 3
        case .ended: 4
        case .cancelled: 5
        case .mayBegin: 6
        default: 0
        }
        // With nothing to scroll back to, the program may get arrow keys instead (the alternate screen), and
        // those bring old messages back into the prompt line. A program that takes the mouse gets the wheel itself.
        if !hasHistory, !ghostty_surface_mouse_captured(surface), event.scrollingDeltaY != 0 { wentIntoLine() }
        ghostty_surface_mouse_scroll(surface, event.scrollingDeltaX * factor, event.scrollingDeltaY * factor, (precise ? 1 : 0) | (momentum << 1))
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        if let surface, ghostty_surface_mouse_captured(surface) { return nil }
        let menu = NSMenu()
        menu.addItem(withTitle: "Copy", action: #selector(copy(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "Paste", action: #selector(paste(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "Select All", action: #selector(selectAll(_:)), keyEquivalent: "")
        return menu
    }

    // MARK: Copy and paste

    private func run(_ action: String) {
        if let surface { _ = ghostty_surface_binding_action(surface, action, UInt(action.utf8.count)) }
    }

    @objc func copy(_ sender: Any?) {
        run("copy_to_clipboard")
    }
    override func selectAll(_ sender: Any?) { run("select_all") }
    @objc func paste(_ sender: Any?) {
        // Files and pictures are copied to the agent; a paste of text stays the terminal's own.
        if takeFiles(from: GhosttyRuntime.shared.pasteboard) { return }
        guard let surface, let text = GhosttyRuntime.shared.pasteboard.string(forType: .string) else { return }
        wentIntoLine(text)
        text.withCString { ghostty_surface_text(surface, $0, UInt(text.utf8.count)) }
    }

    private func files(on pasteboard: NSPasteboard, dropped: Bool = false) -> PasteContent? {
        guard takesFiles?() == true else { return nil }
        switch dropped ? pasteboard.dropContent : pasteboard.agentContent {
        case .text, .nothing: return nil
        case let content: return content
        }
    }

    private func takeFiles(from pasteboard: NSPasteboard, dropped: Bool = false) -> Bool {
        guard let content = files(on: pasteboard, dropped: dropped) else { return false }
        onFiles?(content)
        return true
    }

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { dragOperation(for: sender.draggingPasteboard) }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { drop(sender.draggingPasteboard) }

    /// A terminal under the view of a paused tab takes nothing: nobody sees what would arrive.
    var covered = false

    func dragOperation(for pasteboard: NSPasteboard) -> NSDragOperation {
        !covered && takesFiles?() == true && pasteboard.takesDrop ? .copy : []
    }

    func drop(_ pasteboard: NSPasteboard) -> Bool { !covered && takeFiles(from: pasteboard, dropped: true) }

    // MARK: Keyboard

    override func keyDown(with event: NSEvent) {
        guard let surface else { return interpretKeyEvents([event]) }
        guard passesKey?(event.isARepeat) != false else { return }
        // Any key counts, also one that leaves nothing behind: in doubt, nothing is typed after a limit reset.
        inputAt = Date()
        // Shift or Option with Return is a new line, and what was typed stays.
        let sends = !hasMarkedText() && [kVK_Return, kVK_ANSI_KeypadEnter].contains(Int(event.keyCode))
            && event.modifierFlags.isDisjoint(with: [.shift, .control, .option, .command])
        // A dialog's Return answers it and leaves the line as it was.
        if !sends || dialogOpen?() != true {
            lineClear = sends && !endsInBackslash
            endsInBackslash = event.characters == "\\"
        }
        // While an input method composes, Return is its own.
        if !hasMarkedText(), Self.answersADialog(event) { onAnswerKey?() }

        // Where Option is Alt for the program, the input system must not see it. The event is replaced
        // only when it differs: Korean input depends on getting the original object.
        let forText = Self.flags(ghostty_surface_key_translation_mods(surface, Self.modifiers(event.modifierFlags)))
        var flags = event.modifierFlags
        for flag in [NSEvent.ModifierFlags.shift, .control, .option, .command] {
            if forText.contains(flag) { flags.insert(flag) } else { flags.remove(flag) }
        }
        let translated = flags == event.modifierFlags ? event : NSEvent.keyEvent(
            with: event.type, location: event.locationInWindow, modifierFlags: flags, timestamp: event.timestamp,
            windowNumber: event.windowNumber, context: nil, characters: event.characters(byApplyingModifiers: flags) ?? "",
            charactersIgnoringModifiers: event.charactersIgnoringModifiers ?? "", isARepeat: event.isARepeat, keyCode: event.keyCode) ?? event

        let action = event.isARepeat ? GHOSTTY_ACTION_REPEAT : GHOSTTY_ACTION_PRESS
        let wasComposing = hasMarkedText()
        let layout = wasComposing ? nil : Self.keyboardLayout()
        typedText = []
        defer { typedText = nil }
        offeredToMenus = nil
        interpretKeyEvents([translated])
        // The key switched the input source and is not meant for the program.
        if !wasComposing, layout != Self.keyboardLayout() { return }

        showMarkedText(clear: wasComposing)
        let composing = hasMarkedText() || wasComposing
        func belongsToInputMethod(_ text: String?) -> Bool {
            guard composing, let text, text.unicodeScalars.count == 1 else { return false }
            return text.unicodeScalars.first!.value < 0x20
        }

        let committed = (typedText ?? []).filter { !belongsToInputMethod($0) }
        if wasComposing, typedText?.isEmpty == false {
            committed.forEach { sendKey(action, text: $0) }
            // An arrow that ended the composition still moves the cursor; Korean input leaves it in place for the left one.
            let plain = event.modifierFlags.isDisjoint(with: [.shift, .control, .option, .command])
            let arrows = [kVK_UpArrow, kVK_DownArrow, kVK_RightArrow] + (plain ? [] : [kVK_LeftArrow])
            if arrows.contains(Int(event.keyCode)) { sendKey(action, event, translated: translated) }
        } else if typedText?.isEmpty == false {
            committed.forEach { sendKey(action, event, translated: translated, text: $0) }
        } else if !belongsToInputMethod(event.characters) {
            sendKey(action, event, translated: translated, text: Self.characters(translated), composing: composing)
        }
    }

    private static func answersADialog(_ event: NSEvent) -> Bool {
        guard event.modifierFlags.isDisjoint(with: [.shift, .control, .option, .command]) else { return false }
        if [kVK_Return, kVK_ANSI_KeypadEnter].contains(Int(event.keyCode)) { return true }
        guard let characters = event.characters, characters.count == 1, let character = characters.first else { return false }
        return character.lowercased() == "y" || ("0"..."9").contains(character)
    }

    override func keyUp(with event: NSEvent) { sendKey(GHOSTTY_ACTION_RELEASE, event) }

    override func flagsChanged(with event: NSEvent) {
        let held: Bool
        switch Int(event.keyCode) {
        case kVK_CapsLock: held = event.modifierFlags.contains(.capsLock)
        case kVK_Shift: held = Self.holds(event, NX_DEVICELSHIFTKEYMASK)
        case kVK_RightShift: held = Self.holds(event, NX_DEVICERSHIFTKEYMASK)
        case kVK_Control: held = Self.holds(event, NX_DEVICELCTLKEYMASK)
        case kVK_RightControl: held = Self.holds(event, NX_DEVICERCTLKEYMASK)
        case kVK_Option: held = Self.holds(event, NX_DEVICELALTKEYMASK)
        case kVK_RightOption: held = Self.holds(event, NX_DEVICERALTKEYMASK)
        case kVK_Command: held = Self.holds(event, NX_DEVICELCMDKEYMASK)
        case kVK_RightCommand: held = Self.holds(event, NX_DEVICERCMDKEYMASK)
        default: return
        }
        if hasMarkedText() { return }
        sendKey(held ? GHOSTTY_ACTION_PRESS : GHOSTTY_ACTION_RELEASE, event)
    }

    private static func holds(_ event: NSEvent, _ mask: Int32) -> Bool { event.modifierFlags.rawValue & UInt(mask) != 0 }

    /// Control keys that AppKit would use for itself go to the program. Command keys go to the menus first.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard event.type == .keyDown, window?.firstResponder === self, event.timestamp != 0 else { return false }
        let flags = event.modifierFlags.intersection([.shift, .control, .option, .command])
        if flags.contains(.command) || !flags.contains(.control) {
            // Sent a second time by doCommand, because no menu wanted it.
            if offeredToMenus == event.timestamp {
                offeredToMenus = nil
                keyDown(with: event)
                return true
            }
            offeredToMenus = flags.contains(.command) ? event.timestamp : nil
            return false
        }
        // Control-/ makes AppKit beep; programs know it as Control-_.
        if event.charactersIgnoringModifiers == "/", flags == .control,
           let underscore = NSEvent.keyEvent(with: .keyDown, location: event.locationInWindow, modifierFlags: event.modifierFlags, timestamp: event.timestamp,
                                             windowNumber: event.windowNumber, context: nil, characters: "_", charactersIgnoringModifiers: "_",
                                             isARepeat: event.isARepeat, keyCode: event.keyCode) {
            keyDown(with: underscore)
        } else {
            keyDown(with: event)
        }
        return true
    }

    /// Keeps AppKit from beeping at keys that are commands in a text field.
    override func doCommand(by selector: Selector) {
        if let offeredToMenus, let current = NSApp.currentEvent, current.timestamp == offeredToMenus { NSApp.sendEvent(current) }
    }

    private func sendKey(_ action: ghostty_input_action_e, _ event: NSEvent? = nil, translated: NSEvent? = nil, text: String? = nil, composing: Bool = false) {
        guard let surface else { return }
        var key = ghostty_input_key_s()
        key.action = action
        key.composing = composing
        if let event {
            key.keycode = UInt32(event.keyCode)
            key.mods = Self.modifiers(event.modifierFlags)
            // Control and Command never help to make the text; the others are taken to have done so.
            key.consumed_mods = Self.modifiers((translated ?? event).modifierFlags.subtracting([.control, .command]))
            if event.type != .flagsChanged {
                key.unshifted_codepoint = event.characters(byApplyingModifiers: [])?.unicodeScalars.first?.value ?? 0
            }
        }
        // Ghostty makes the control characters itself, from the key and its modifiers.
        if let text, let first = text.utf8.first, first >= 0x20 {
            text.withCString { key.text = $0; _ = ghostty_surface_key(surface, key) }
        } else {
            _ = ghostty_surface_key(surface, key)
        }
    }

    private static func characters(_ event: NSEvent) -> String? {
        guard let characters = event.characters else { return nil }
        if characters.unicodeScalars.count == 1, let value = characters.unicodeScalars.first?.value {
            if value < 0x20 { return event.characters(byApplyingModifiers: event.modifierFlags.subtracting(.control)) }
            // Function keys come as private characters.
            if (0xF700...0xF8FF).contains(value) { return nil }
        }
        return characters
    }

    private static let modifierPairs: [(NSEvent.ModifierFlags, ghostty_input_mods_e)] = [
        (.shift, GHOSTTY_MODS_SHIFT), (.control, GHOSTTY_MODS_CTRL), (.option, GHOSTTY_MODS_ALT), (.command, GHOSTTY_MODS_SUPER), (.capsLock, GHOSTTY_MODS_CAPS),
    ]
    private static let rightSidePairs: [(Int32, ghostty_input_mods_e)] = [
        (NX_DEVICERSHIFTKEYMASK, GHOSTTY_MODS_SHIFT_RIGHT), (NX_DEVICERCTLKEYMASK, GHOSTTY_MODS_CTRL_RIGHT),
        (NX_DEVICERALTKEYMASK, GHOSTTY_MODS_ALT_RIGHT), (NX_DEVICERCMDKEYMASK, GHOSTTY_MODS_SUPER_RIGHT),
    ]

    private static func modifiers(_ flags: NSEvent.ModifierFlags) -> ghostty_input_mods_e {
        var bits: UInt32 = 0
        for (flag, mod) in modifierPairs where flags.contains(flag) { bits |= mod.rawValue }
        for (mask, mod) in rightSidePairs where flags.rawValue & UInt(mask) != 0 { bits |= mod.rawValue }
        return ghostty_input_mods_e(bits)
    }

    private static func flags(_ mods: ghostty_input_mods_e) -> NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        for (flag, mod) in modifierPairs where mods.rawValue & mod.rawValue != 0 { flags.insert(flag) }
        return flags
    }

    private static func keyboardLayout() -> String? {
        guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let id = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
        return Unmanaged<CFString>.fromOpaque(id).takeUnretainedValue() as String
    }

    /// Shows the text an input method is still composing at the cursor.
    private func showMarkedText(clear: Bool) {
        guard let surface else { return }
        if hasMarkedText() {
            markedText.withCString { ghostty_surface_preedit(surface, $0, UInt(markedText.utf8.count)) }
        } else if clear {
            ghostty_surface_preedit(surface, nil, 0)
        }
    }

    // MARK: Accessibility

    override func accessibilityValue() -> Any? { screenText }
    override func accessibilitySelectedText() -> String? { selectedText }
}

extension GhosttyTerminalView: NSMenuItemValidation {
    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(copy(_:)): return surface.map { ghostty_surface_has_selection($0) } ?? false
        case #selector(paste(_:)): return GhosttyRuntime.shared.pasteboard.availableType(from: [.string]) != nil || files(on: GhosttyRuntime.shared.pasteboard) != nil
        default: return true
        }
    }
}

extension GhosttyTerminalView: @preconcurrency NSTextInputClient {
    func hasMarkedText() -> Bool { !markedText.isEmpty }
    func markedRange() -> NSRange { hasMarkedText() ? NSRange(location: 0, length: markedText.utf16.count) : NSRange(location: NSNotFound, length: 0) }
    func selectedRange() -> NSRange { NSRange(location: 0, length: 0) }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }
    func characterIndex(for point: NSPoint) -> Int { 0 }

    private static func plain(_ string: Any) -> String { (string as? NSAttributedString)?.string ?? string as? String ?? "" }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        markedText = Self.plain(string)
        // Within a key press, keyDown shows it when the input method is done.
        if typedText == nil { showMarkedText(clear: true) }
    }

    func unmarkText() {
        guard hasMarkedText() else { return }
        markedText = ""
        showMarkedText(clear: true)
    }

    func insertText(_ string: Any, replacementRange: NSRange) {
        unmarkText()
        let text = Self.plain(string)
        if typedText != nil { typedText?.append(text) } else if !text.isEmpty { type(text) }
    }

    /// Where the input method shows its candidates: at the cursor.
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        guard let surface, let window else { return .zero }
        var x = 0.0, y = 0.0, width = 0.0, height = 0.0
        ghostty_surface_ime_point(surface, &x, &y, &width, &height)
        return window.convertToScreen(convert(NSRect(x: x, y: bounds.height - y, width: width, height: height), to: nil))
    }
}
