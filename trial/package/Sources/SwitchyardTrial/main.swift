import AppKit
import CoreSpotlight

/// Without arguments the app stays and logs what it is handed. With one argument it
/// does that one thing, writes app-<command>.txt and ends.
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        let arguments = Array(CommandLine.arguments.dropFirst())
        // Anything macOS itself may pass is not a command.
        let known = ["write", "orphan", "query", "query-orphan", "delete", "delete-all", "entities", "query-entities"]
        let command = arguments.first(where: known.contains) ?? ""
        // Evidence that a "nothing arrived" is not a handler that was never registered.
        let urls = responds(to: NSSelectorFromString("application:openURLs:"))
        let activity = responds(to: NSSelectorFromString("application:continueUserActivity:restorationHandler:"))
        TrialLog.write("LAUNCH command=\(command) handlesURLs=\(urls) handlesActivity=\(activity)")
        if command.isEmpty {
            #if TRIAL_INTENTS
            TrialIntents.announce()
            #endif
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 45) {
            TrialLog.finish(command, "error: no answer from macOS in 45 seconds")
        }
        run(command)
    }

    private func run(_ command: String) {
        switch command {
        case "write": TrialIndex.writeItems()
        case "orphan": TrialIndex.writeOrphan()
        case "query": TrialIndex.query("zyxtrial", command: command)
        case "query-orphan": TrialIndex.query("wqxorphan", command: command)
        case "delete": TrialIndex.delete([TrialIndex.items, TrialIndex.entities], includeDefault: false, command: command)
        case "delete-all":
            let all = [TrialIndex.items, TrialIndex.orphan, TrialIndex.entities]
            #if TRIAL_INTENTS
            Task {
                await TrialIntents.deleteEntities()
                TrialIndex.delete(all, includeDefault: true, command: command)
            }
            #else
            TrialIndex.delete(all, includeDefault: true, command: command)
            #endif
        #if TRIAL_INTENTS
        case "entities":
            Task { TrialLog.finish(command, await TrialIntents.indexEntities()) }
        case "query-entities": TrialIndex.query("qvxintent", command: command)
        #endif
        default: TrialLog.finish(command, "error: this build does not know the command")
        }
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls { TrialLog.write("URL \(url.absoluteString)") }
    }

    func application(_ application: NSApplication, continue userActivity: NSUserActivity,
                     restorationHandler: @escaping ([any NSUserActivityRestoring]) -> Void) -> Bool {
        let id = userActivity.userInfo?[CSSearchableItemActivityIdentifier] as? String ?? "(none)"
        let isItem = userActivity.activityType == CSSearchableItemActionType
        TrialLog.write("CONTINUE type=\(userActivity.activityType) searchableItem=\(isItem) id=\(id)")
        return true
    }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
