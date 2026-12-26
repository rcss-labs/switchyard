import AppKit
import Foundation
import SwiftUI
import SwitchyardKit
import UserNotifications

enum NotificationAction: Sendable {
    case open(sessionId: String?, kind: NoticeKind, connector: String?)
    case answer(AskNotice, NoticeReply)
}

/// The red number on the app's icon in the Dock: how many agents ask the owner something.
@MainActor
enum IconBadge {
    static func show(waiting: Int) { NSApp.dockTile.badgeLabel = waiting > 0 ? "\(waiting)" : nil }
}

/// The question notifications that are wanted, by id.
struct AskedNotices {
    private var byId: [String: AskNotice] = [:]
    mutating func put(_ notice: AskNotice) { byId[notice.id] = notice }
    mutating func remove(_ id: String) { byId[id] = nil }
    subscript(id: String) -> AskNotice? { byId[id] }
    var all: [AskNotice] { Array(byId.values) }
    var ids: [String] { Array(byId.keys) }
    /// Its question has not ended, and no newer notification took its place.
    func wants(_ notice: AskNotice) -> Bool { byId[notice.id] == notice }
    /// Of what is on screen, the questions that an earlier run left there: nothing would ever withdraw them.
    func leftOver(_ delivered: [String]) -> [String] { delivered.filter { $0.hasPrefix("ask-") && byId[$0] == nil } }
}

/// Native notifications. One with a question stays until the question ends; one of a pull request until it is opened or out of
/// date; the others remove themselves after five seconds, and the menu bar item keeps the count.
final class SystemNotifier: NSObject, Notifying, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private let enabled: Bool
    private let handler: @Sendable (NotificationAction) -> Void
    init(handler: @escaping @Sendable (NotificationAction) -> Void) {
        let env = ProcessInfo.processInfo.environment
        enabled = env["SWITCHYARD_NO_NOTIFICATIONS"] != "1" && Bundle.main.bundleIdentifier != nil
        self.handler = handler
        super.init()
    }

    /// Triggers the system permission dialog, so it is only called when the user has a real window open.
    func activate() {
        guard enabled else { return }
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
    }

    /// The question notifications that are out, for their buttons.
    private let lock = NSLock()
    private var asked = AskedNotices()
    /// The notifications of pull requests that are out.
    private var kept: Set<String> = []

    private static let replyAction = "reply", openAction = "open"

    static func category(for notice: AskNotice) -> UNNotificationCategory {
        var actions = notice.choices.enumerated().map { UNNotificationAction(identifier: "answer-\($0.offset)", title: $0.element.title) }
        if notice.reply {
            actions.append(UNTextInputNotificationAction(identifier: replyAction, title: "Reply…", options: [], textInputButtonTitle: "Send", textInputPlaceholder: ""))
        }
        if notice.open { actions.append(UNNotificationAction(identifier: openAction, title: "Open", options: .foreground)) }
        return UNNotificationCategory(identifier: notice.id, actions: actions, intentIdentifiers: [])
    }

    /// The answer of an action; nil for one that opens the agent.
    static func reply(_ action: String, text: String?) -> NoticeReply? {
        if action == replyAction { return text.map(NoticeReply.text) }
        return action.hasPrefix("answer-") ? Int(action.dropFirst(7)).map(NoticeReply.button) : nil
    }

    func ask(_ notice: AskNotice) {
        guard enabled else { return }
        let center = UNUserNotificationCenter.current()
        center.setNotificationCategories(categories { $0.put(notice) })
        // Read back, so that the buttons are known before the notification is shown.
        center.getNotificationCategories { _ in
            let content = Self.content(kind: .waitingOnYou, title: notice.title, body: notice.body, sessionId: notice.sessionId, connector: nil)
            content.categoryIdentifier = notice.id
            // The question may have ended meanwhile.
            guard self.lock.withLock({ self.asked.wants(notice) }) else { return }
            self.deliver(content, id: notice.id, stays: notice.stays)
        }
    }

    func withdraw(_ id: String) {
        guard enabled else { return }
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: [id])
        center.removeDeliveredNotifications(withIdentifiers: [id])
        lock.withLock { _ = kept.remove(id) }
        center.setNotificationCategories(categories { $0.remove(id) })
    }

    /// At start: what a crash left. macOS lists what it still shows.
    func withdrawLeftOver() {
        guard enabled else { return }
        UNUserNotificationCenter.current().getDeliveredNotifications { delivered in
            let ids = delivered.map(\.request.identifier)
            let left = self.lock.withLock { self.asked.leftOver(ids) }
            UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: left)
        }
    }

    /// At quit: nothing would withdraw a question's notification once the app is gone.
    func withdrawAll() {
        guard enabled else { return }
        let ids = lock.withLock {
            let ids = asked.ids + Array(kept)
            asked = AskedNotices()
            kept = []
            return ids
        }
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: ids)
        center.removeDeliveredNotifications(withIdentifiers: ids)
    }

    func tell(_ id: String, title: String, body: String, sessionId: String) {
        guard enabled else { return }
        deliver(Self.content(kind: .waitingOnYou, title: title, body: body, sessionId: sessionId, connector: nil), id: id, stays: false)
    }

    private func categories(_ change: (inout AskedNotices) -> Void) -> Set<UNNotificationCategory> {
        lock.withLock {
            change(&asked)
            return Set(asked.all.map(Self.category(for:)))
        }
    }

    private static func content(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.userInfo = ["kind": kind.rawValue, "session_id": sessionId ?? "", "connector": connector ?? ""]
        return content
    }

    private func deliver(_ content: UNNotificationContent, id: String, stays: Bool) {
        let center = UNUserNotificationCenter.current()
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
        guard !stays else { return }
        DispatchQueue.global().asyncAfter(deadline: .now() + 5) {
            center.removeDeliveredNotifications(withIdentifiers: [id])
        }
    }

    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {
        guard enabled else { return }
        let content = Self.content(kind: kind, title: title, body: body, sessionId: sessionId, connector: connector)
        // One of a pull request stays until it is opened or out of date.
        if let sessionId, PullNotice.kinds.contains(kind) {
            let id = PullNotice.id(sessionId, kind)
            lock.withLock { _ = kept.insert(id) }
            deliver(content, id: id, stays: true)
        } else {
            // The summary of a hold is the one word of what was held: it stays.
            deliver(content, id: UUID().uuidString, stays: kind == .holdSummary)
        }
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .sound, .list]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let notice = lock.withLock { asked[response.notification.request.identifier] }
        if let notice, let reply = Self.reply(response.actionIdentifier, text: (response as? UNTextInputNotificationResponse)?.userText) {
            handler(.answer(notice, reply))
            return
        }
        let info = response.notification.request.content.userInfo
        let sid = (info["session_id"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let kind = (info["kind"] as? String).flatMap(NoticeKind.init(rawValue:)) ?? .agentFinished
        let connector = (info["connector"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        handler(.open(sessionId: sid, kind: kind, connector: connector))
    }
}

/// Starts the LaunchAgent that the installer registered; the app never installs or runs Core itself.
enum CoreLauncher {
    static let label = "com.rcsslabs.switchyard.core"

    static let plist = "/Library/LaunchAgents/\(label).plist"

    /// Returns nil on success, otherwise the error text from launchctl. An update that could not
    /// register the job again (the old one was still going away) leaves it missing: it is registered
    /// first, which also starts it.
    static func kickstart() async -> String? {
        guard CoreStartPolicy.mayStartInstalledCore(environment: ProcessInfo.processInfo.environment) else {
            return "This app uses a Core of its own (SWITCHYARD_SOCKET); the installed one is not started."
        }
        if await run(["print", "gui/\(getuid())/\(label)"]) != nil,
           FileManager.default.fileExists(atPath: plist) {
            return await run(["bootstrap", "gui/\(getuid())", plist])
        }
        return await run(["kickstart", "gui/\(getuid())/\(label)"])
    }

    private static func run(_ arguments: [String]) async -> String? {
        await withCheckedContinuation { cont in
            DispatchQueue.global().async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
                p.arguments = arguments
                let pipe = Pipe()
                p.standardError = pipe
                p.standardOutput = pipe
                do { try p.run() } catch { cont.resume(returning: "Could not run launchctl: \(error.localizedDescription)"); return }
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                p.waitUntilExit()
                let text = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
                cont.resume(returning: p.terminationStatus == 0 ? nil : (text.isEmpty ? "launchctl exited with status \(p.terminationStatus)" : text))
            }
        }
    }
}

/// Opens an agent's folder the way `WorkspaceAction` decided. Applications are found by bundle id and
/// given the folder as a document; no shell is involved.
@MainActor
enum WorkspaceOpener {
    private static var vscodeURL: URL? {
        WorkspaceAction.vscodeBundleIds.lazy.compactMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) }.first
    }

    static func action(for session: Session) -> WorkspaceAction {
        var isDirectory: ObjCBool = false
        let exists = FileManager.default.fileExists(atPath: WorkspaceAction.folderPath(of: session), isDirectory: &isDirectory) && isDirectory.boolValue
        return WorkspaceAction.decide(session: session, vscodeInstalled: vscodeURL != nil, folderExists: exists)
    }

    /// One file, in VS Code when it is there, else shown in the Finder.
    static func openFile(_ file: URL) {
        if let app = vscodeURL { NSWorkspace.shared.open([file], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration()) }
        else { NSWorkspace.shared.activateFileViewerSelecting([file]) }
    }

    static func open(_ action: WorkspaceAction, session: Session) {
        guard action.isEnabled else { return }
        let folder = URL(fileURLWithPath: WorkspaceAction.folderPath(of: session), isDirectory: true)
        switch action.target {
        case .vscode:
            if let app = vscodeURL { NSWorkspace.shared.open([folder], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration()) }
            else { NSWorkspace.shared.activateFileViewerSelecting([folder]) }
        case .finder:
            NSWorkspace.shared.activateFileViewerSelecting([folder])
        }
    }
}
