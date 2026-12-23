/// Whether the dialog of the question is what the terminal shows. A CLI wraps and indents what it prints, so only
/// letters and digits are compared.
///
/// Codex asks for several commands at once and shows their dialogs in an order of its own. A command's dialog has
/// it in a line that starts with `$ `; the last such line is the dialog's, older ones are further up.
public enum DialogText {
    /// The dialog's closing words are in this many lines at the end.
    static let lines = 5
    /// And the header of a command's dialog in this many.
    static let headerLines = 12
    /// This much of a long command is compared.
    static let commandLength = 120

    public static func isOn(_ screen: String, text: String, command: String? = nil) -> Bool {
        let shown = screen.split(whereSeparator: \.isNewline).filter { !$0.allSatisfy(\.isWhitespace) }
        guard words(shown.suffix(lines).joined()).contains(words(text)) else { return false }
        let wanted = words(command ?? "")
        // An edit or another tool: a command's dialog is not its own.
        guard !wanted.isEmpty else { return !words(shown.suffix(headerLines).joined()).contains(words("run the following command")) }
        let trimmed = shown.map { $0.drop(while: \.isWhitespace) }
        guard let start = trimmed.lastIndex(where: { $0.hasPrefix("$ ") }) else { return true }
        // Never more than the command on its line, and all of it from there on: `rm -rf build` is not
        // `rm -rf build/cache`.
        return wanted.hasPrefix(words(trimmed[start].dropFirst(2)))
            && words(trimmed[start...].joined().dropFirst(2)).hasPrefix(wanted.prefix(commandLength))
    }

    private static func words(_ text: some StringProtocol) -> String { String(text.filter { $0.isLetter || $0.isNumber }).lowercased() }
}
