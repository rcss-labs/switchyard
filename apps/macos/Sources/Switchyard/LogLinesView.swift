import AppKit
import SwiftUI
import SwitchyardKit

// The lines of a log. It draws what is on screen and nothing else: the scroller stands for line numbers,
// not for a tall view, so ten million lines cost what twenty do.

struct LogLinesList: NSViewRepresentable {
    let tab: LogTab
    let model: LogReaderModel
    let copy: () -> Void

    func makeNSView(context: Context) -> LogLinesView { LogLinesView() }

    func updateNSView(_ view: LogLinesView, context: Context) {
        let tab = tab, model = model
        view.onRows = { model.setRows($0, of: tab) }
        view.onScroll = { model.scroll(to: $0, of: tab) }
        view.onSelect = { model.select($0, extending: $1, in: tab) }
        view.onCopy = copy
        view.show(.init(total: tab.total, top: tab.top, lines: tab.lines, selection: tab.selection, digits: String(max(1, tab.file.lines)).count, withDay: tab.coversDays))
        // Another log, or one seen again: the model is told the height once more.
        view.tellRows(of: tab.key)
    }
}

final class LogLinesView: NSView {
    struct Shown: Equatable {
        var total = 0, top = 1
        var lines: [Int: LogLine] = [:]
        var selection: ClosedRange<Int>?
        var digits = 1
        var withDay = false
    }

    static let rowHeight: CGFloat = 17
    var onRows: (Int) -> Void = { _ in }
    var onScroll: (Int) -> Void = { _ in }
    var onSelect: (Int, Bool) -> Void = { _, _ in }
    var onCopy: () -> Void = {}
    private(set) var shown = Shown()
    private let scroller = NSScroller()
    /// The log on screen, and the one whose height the model was told.
    private var wanted: UUID?
    private var told: UUID?
    private var toldRows = 0
    private var scrolled: CGFloat = 0
    /// Characters scrolled away at the left of the text.
    private var column: CGFloat = 0

    private static let font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
    private static let characterWidth = ("0" as NSString).size(withAttributes: [.font: font]).width

    override init(frame: NSRect) {
        super.init(frame: frame)
        // A row that is only partly on screen must not be drawn over what is below.
        clipsToBounds = true
        scroller.scrollerStyle = .legacy
        scroller.target = self
        scroller.action = #selector(scrollerMoved)
        addSubview(scroller)
    }

    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }

    var rows: Int { max(0, Int(bounds.height / Self.rowHeight)) }

    func show(_ new: Shown) {
        guard new != shown else { return }
        shown = new
        placeKnob()
        needsDisplay = true
        NSAccessibility.post(element: self, notification: .layoutChanged)
    }

    private func placeKnob() {
        let end = max(1, shown.total - rows + 1)
        scroller.isEnabled = end > 1
        scroller.knobProportion = shown.total > 0 ? min(1, CGFloat(rows) / CGFloat(shown.total)) : 1
        scroller.doubleValue = end > 1 ? Double(shown.top - 1) / Double(end - 1) : 0
    }

    func tellRows(of tab: UUID) {
        wanted = tab
        guard rows > 0, told != tab || toldRows != rows else { return }
        told = tab
        toldRows = rows
        let rows = rows
        DispatchQueue.main.async { [weak self] in self?.onRows(rows) }
    }

    override func layout() {
        super.layout()
        let width = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        scroller.frame = NSRect(x: bounds.width - width, y: 0, width: width, height: bounds.height)
        if let wanted { tellRows(of: wanted) }
        placeKnob()
        needsDisplay = true
    }

    /// What one row says, left to right: the number, the time, the level, the text.
    private func parts(_ line: LogLine) -> (number: String, time: String, level: String, text: String) {
        var text = line.text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).joined(separator: " ").replacingOccurrences(of: "\t", with: "    ")
        if line.more == true { text = "    " + text }
        return (String(line.n), line.at.map { LogClock.line($0, withDay: shown.withDay) } ?? "", line.level?.short ?? "", text)
    }

    override func draw(_ dirtyRect: NSRect) {
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byClipping
        paragraph.baseWritingDirection = .leftToRight
        func put(_ text: String, x: CGFloat, y: CGFloat, width: CGFloat, color: NSColor) {
            (text as NSString).draw(in: NSRect(x: x, y: y + 1.5, width: max(0, width), height: Self.rowHeight),
                                    withAttributes: [.font: Self.font, .foregroundColor: color, .paragraphStyle: paragraph])
        }
        let wide = Self.characterWidth
        let numbers = CGFloat(shown.digits) * wide + 8, times = CGFloat(shown.withDay ? 14 : 12) * wide + 8, levels = 3 * wide + 8
        let textX = 6 + numbers + times + levels, width = bounds.width - scroller.frame.width
        for i in 0...rows {
            let position = shown.top + i
            guard position <= shown.total else { break }
            let y = CGFloat(i) * Self.rowHeight
            guard NSRect(x: 0, y: y, width: width, height: Self.rowHeight).intersects(dirtyRect) else { continue }
            if shown.selection?.contains(position) == true {
                NSColor.selectedContentBackgroundColor.withAlphaComponent(0.28).setFill()
                NSRect(x: 0, y: y, width: width, height: Self.rowHeight).fill()
            }
            guard let line = shown.lines[position] else {
                put("…", x: textX, y: y, width: 40, color: .tertiaryLabelColor)
                continue
            }
            let parts = parts(line)
            let number = String(repeating: " ", count: max(0, shown.digits - parts.number.count)) + parts.number
            let tint: NSColor = line.level == .error ? .systemRed : line.level == .warning ? .systemOrange : .secondaryLabelColor
            put(number, x: 6, y: y, width: numbers, color: .tertiaryLabelColor)
            put(parts.time, x: 6 + numbers, y: y, width: times, color: .secondaryLabelColor)
            put(parts.level, x: 6 + numbers + times, y: y, width: levels, color: tint)
            // Only what fits is measured and drawn: a line may be 64 KB.
            var text = CopyText.visible(String(parts.text.dropFirst(Int(column)).prefix(Int((width - textX) / wide) + 8)))
            if let cut = line.cutWords, parts.text.count - Int(column) < Int((width - textX) / wide) { text += "  [\(cut)]" }
            put(text, x: textX, y: y, width: width - textX, color: line.level == .error ? .systemRed : .labelColor)
        }
    }

    // MARK: Moving

    private func move(by lines: Int) { if lines != 0 { onScroll(shown.top + lines) } }

    override func scrollWheel(with event: NSEvent) {
        if abs(event.scrollingDeltaX) > abs(event.scrollingDeltaY) {
            column = max(0, column - event.scrollingDeltaX / (event.hasPreciseScrollingDeltas ? Self.characterWidth : 0.25))
            needsDisplay = true
            return
        }
        scrolled -= event.scrollingDeltaY / (event.hasPreciseScrollingDeltas ? Self.rowHeight : 1.0 / 3)
        let whole = Int(scrolled)
        scrolled -= CGFloat(whole)
        move(by: whole)
    }

    @objc private func scrollerMoved() {
        switch scroller.hitPart {
        case .decrementPage: move(by: -max(1, rows - 1))
        case .incrementPage: move(by: max(1, rows - 1))
        default: onScroll(1 + Int((scroller.doubleValue * Double(max(0, shown.total - rows))).rounded()))
        }
    }

    private func position(of event: NSEvent) -> Int { shown.top + Int((convert(event.locationInWindow, from: nil).y / Self.rowHeight).rounded(.down)) }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        onSelect(position(of: event), event.modifierFlags.contains(.shift))
    }

    override func mouseDragged(with event: NSEvent) {
        let at = position(of: event)
        if at < shown.top { move(by: -1) } else if at >= shown.top + rows { move(by: 1) }
        onSelect(min(max(1, at), shown.total), true)
    }

    override func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .upArrow: move(by: -1)
        case .downArrow: move(by: 1)
        case .pageUp: move(by: -max(1, rows - 1))
        case .pageDown: move(by: max(1, rows - 1))
        case .home: onScroll(1)
        case .end: onScroll(shown.total)
        case .leftArrow: column = max(0, column - 8); needsDisplay = true
        case .rightArrow: column += 8; needsDisplay = true
        default: super.keyDown(with: event)
        }
    }

    @objc func copy(_ sender: Any?) { onCopy() }

    // MARK: VoiceOver

    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { .list }
    override func accessibilityLabel() -> String? { "Lines of the log" }

    override func accessibilityChildren() -> [Any]? {
        (0..<rows).compactMap { i in
            let position = shown.top + i
            guard let line = shown.lines[position] else { return nil }
            let parts = parts(line)
            let frame = NSAccessibility.screenRect(fromView: self, rect: NSRect(x: 0, y: CGFloat(i) * Self.rowHeight, width: bounds.width, height: Self.rowHeight))
            let element = NSAccessibilityElement.element(withRole: .staticText, frame: frame,
                                                         label: ["line \(parts.number)", line.level?.short ?? "", parts.time, CopyText.visible(String(parts.text.prefix(500)))].filter { !$0.isEmpty }.joined(separator: ", "),
                                                         parent: self)
            return element
        }
    }
}
