/// Whether the dialog of the question is what the terminal shows. A CLI wraps and indents what it prints, so the
/// closing words are compared by letters and digits only.
///
/// Codex asks for several commands and edits at once and shows their dialogs in an order of its own. A dialog's
/// header begins with "Would you like to", and a command's has the command below it in a line that starts with
/// `$ `. A long command pushes both off the screen.
public enum DialogText {
    /// The dialog's closing words are in this many lines at the end.
    static let lines = 5
    /// This much of a long command is compared.
    static let commandLength = 120

    public static func isOn(_ screen: String, text: String, command: String? = nil) -> Bool {
        let shown = screen.split(whereSeparator: \.isNewline).filter { !$0.allSatisfy(\.isWhitespace) }
        guard words(shown.suffix(lines).joined()).contains(words(text)) else { return false }
        let trimmed = shown.map { $0.drop(while: \.isWhitespace) }
        let header = trimmed.lastIndex { $0.hasPrefix("Would you like to") }
        let wanted = bare(command ?? "")
        // The header of the other kind of dialog.
        if let header, words(trimmed[header]).contains(words("run the following command")) == wanted.isEmpty { return false }
        guard !wanted.isEmpty else { return true }
        guard let start = trimmed[(header ?? 0)...].lastIndex(where: { $0.hasPrefix("$ ") }) else { return header == nil }
        // Never more than the command on its line, and all of it from there on. Only white space may differ:
        // `rm -rf build` is not `rm -rf build/cache`, and `./tmp` is not `/tmp`.
        return wanted.hasPrefix(bare(trimmed[start].dropFirst(2)))
            && bare(trimmed[start...].joined().dropFirst(2)).hasPrefix(wanted.prefix(commandLength))
    }

    private static func words(_ text: some StringProtocol) -> String { String(text.filter { $0.isLetter || $0.isNumber }).lowercased() }
    private static func bare(_ text: some StringProtocol) -> String { String(text.filter { !$0.isWhitespace }) }
}
