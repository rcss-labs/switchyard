/// Codex's dialog comes only after all its hooks have ended. Until its closing words are on the screen, a key
/// typed for it is lost. With several commands asked at once the dialogs come one after the other, in the order in
/// which the hooks end, so the command on the screen has to be the question's own.
public enum DialogText {
    static let lines = 5

    public static func isOn(_ screen: String, text: String, detail: String? = nil) -> Bool {
        let shown = screen.split(whereSeparator: \.isNewline).filter { !$0.allSatisfy(\.isWhitespace) }
        // Joined, so that a wrap in the middle of the words is no matter.
        guard words(shown.suffix(lines).joined()).contains(words(text)) else { return false }
        let wanted = words(detail?.split(whereSeparator: \.isNewline).first { !$0.allSatisfy(\.isWhitespace) } ?? "")
        let commands = shown.compactMap { line -> String? in
            let line = line.drop(while: \.isWhitespace)
            return line.hasPrefix("$ ") ? words(line.dropFirst(2)) : nil
        }
        // An edit's dialog has no such line.
        guard !wanted.isEmpty, !commands.isEmpty else { return true }
        // A terminal cuts or wraps a long command: the shorter of the two counts.
        return commands.contains { !$0.isEmpty && (wanted.hasPrefix($0) || $0.hasPrefix(wanted)) }
    }

    private static func words(_ text: some StringProtocol) -> String { String(text.filter { $0.isLetter || $0.isNumber }).lowercased() }
}
