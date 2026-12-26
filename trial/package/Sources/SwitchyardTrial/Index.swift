import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

enum TrialIndex {
    static let items = "sy-trial-items"
    /// Never cleared before the app is deleted: shows whether macOS drops it by itself.
    static let orphan = "sy-trial-orphan"
    static let entities = "sy-trial-entities"

    static let names = ["zyxtrial-login-fix", "zyxtrial-mongo-move", "zyxtrial-docs-tidy"]

    static func describe(_ error: Error?) -> String {
        guard let error = error as NSError? else { return "ok" }
        return "error domain=\(error.domain) code=\(error.code) \(error.localizedDescription) \(error.userInfo)"
    }

    private static func item(_ id: String, _ title: String) -> CSSearchableItem {
        let attributes = CSSearchableItemAttributeSet(contentType: UTType.text)
        attributes.title = title
        attributes.displayName = title
        attributes.contentDescription = "made-up item of the Switchyard trial"
        attributes.keywords = [title]
        return CSSearchableItem(uniqueIdentifier: id, domainIdentifier: "trial", attributeSet: attributes)
    }

    static func writeItems() {
        TrialLog.write("isIndexingAvailable=\(CSSearchableIndex.isIndexingAvailable())")
        let list = names.map { item("id-" + $0, $0) }
        CSSearchableIndex(name: items).indexSearchableItems(list) { error in
            TrialLog.finish("write", describe(error))
        }
    }

    static func writeOrphan() {
        let one = [item("id-wqxorphan", "wqxorphan-left-behind")]
        CSSearchableIndex(name: orphan).indexSearchableItems(one) { error in
            TrialLog.finish("orphan", describe(error))
        }
    }

    /// Asks Core Spotlight for this app's own items whose title starts with the prefix.
    static func query(_ prefix: String, command: String) {
        let context = CSSearchQueryContext()
        context.fetchAttributes = ["title", "displayName"]
        let text = "title == \"\(prefix)*\"cd || displayName == \"\(prefix)*\"cd"
        let query = CSSearchQuery(queryString: text, queryContext: context)
        let lock = NSLock()
        var found: [String] = []
        query.foundItemsHandler = { batch in
            lock.lock()
            found += batch.map { "\($0.uniqueIdentifier) [\($0.attributeSet.title ?? $0.attributeSet.displayName ?? "")]" }
            lock.unlock()
        }
        query.completionHandler = { error in
            lock.lock()
            let list = found
            lock.unlock()
            let status = error == nil ? "ok" : describe(error)
            TrialLog.finish(command, "\(status)\ncount=\(list.count)\n\(list.joined(separator: "\n"))")
        }
        query.start()
        // The query must outlive this function.
        keptQuery = query
    }

    private static var keptQuery: CSSearchQuery?

    static func delete(_ indexNames: [String], includeDefault: Bool, command: String) {
        var indexes = indexNames.map { CSSearchableIndex(name: $0) }
        if includeDefault { indexes.append(CSSearchableIndex.default()) }
        let group = DispatchGroup()
        let lock = NSLock()
        var errors: [String] = []
        for index in indexes {
            group.enter()
            index.deleteAllSearchableItems { error in
                if error != nil {
                    lock.lock()
                    errors.append(describe(error))
                    lock.unlock()
                }
                group.leave()
            }
        }
        group.notify(queue: .main) {
            TrialLog.finish(command, errors.isEmpty ? "ok" : errors.joined(separator: "\n"))
        }
    }
}
