/// Codex's dialog comes only after all its hooks have ended. Until its closing words are on the screen, a key
/// typed for it is lost.
public enum DialogText {
    static let lines = 5

    public static func isOn(_ screen: String, text: String) -> Bool {
        func words(_ text: some StringProtocol) -> String { String(text.filter { $0.isLetter || $0.isNumber }).lowercased() }
        // Joined, so that a wrap in the middle of the words is no matter.
        let last = screen.split(separator: "\n").filter { !$0.allSatisfy(\.isWhitespace) }.suffix(Self.lines)
        return words(last.joined()).contains(words(text))
    }
}
