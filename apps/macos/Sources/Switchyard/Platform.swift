import AppKit
import Foundation
import SwiftUI
import SwitchyardKit
import UserNotifications

enum NotificationAction: Sendable {
    case open(sessionId: String?, kind: NoticeKind, connector: String?)
}

/// The red number on the app's icon in the Dock: how many agents ask the owner something.
@MainActor
enum IconBadge {
    static func show(waiting: Int) { NSApp.dockTile.badgeLabel = waiting > 0 ? "\(waiting)" : nil }
}

/// Native notifications. They remove themselves after five seconds; the menu bar item keeps the count.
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

    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {
        guard enabled else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.userInfo = ["kind": kind.rawValue, "session_id": sessionId ?? "", "connector": connector ?? ""]
        let id = UUID().uuidString
        let center = UNUserNotificationCenter.current()
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
        DispatchQueue.global().asyncAfter(deadline: .now() + 5) {
            center.removeDeliveredNotifications(withIdentifiers: [id])
        }
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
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
