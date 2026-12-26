import Foundation

/// Suggested branch names for the Send-to-agent sheet (design 6.1): `DO-4631-dev-mongo-to-docdb`.
public enum BranchNaming {
    static func slug(_ s: String) -> String {
        let mapped = s.map { $0.isASCII && ($0.isLetter || $0.isNumber) ? $0 : Character("-") }
        return String(mapped).split(separator: "-", omittingEmptySubsequences: true).joined(separator: "-")
    }

    public static func suggest(externalId: String, title: String, maxLength: Int = 50) -> String {
        let key = slug(externalId)
        let words = slug(title).lowercased().split(separator: "-").map(String.init)
        var name = key
        for w in words {
            if name.count + 1 + w.count > maxLength { break }
            name += name.isEmpty ? w : "-" + w
        }
        return name
    }

    public static func suggest(for item: SourceItem) -> String {
        // Never the ARN, the account or the anomaly's id.
        if item.source == .aws { return suggest(externalId: item.awsKind.lowercased(), title: item.title) }
        let number = item.number ?? ""
        // "#4812" alone does not say what is numbered.
        return suggest(externalId: item.source == .yumdrake ? "run-" + number : number, title: item.title)
    }

    public static func scratch(date: String, n: Int) -> String { "scratch/\(date)-\(n)" }
}
