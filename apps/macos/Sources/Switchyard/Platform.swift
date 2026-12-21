import AppKit
import Foundation
import LocalAuthentication
import SwiftUI
import SwitchyardKit
import UserNotifications

/// Touch ID (or the login password) before admin changes. Skipped only when the app is
/// pointed at a test socket and SWITCHYARD_NO_AUTH=1, so tests and screenshots never prompt.
struct TouchIDAuthenticator: AdminAuthenticating {
    static var bypassed: Bool {
        let env = ProcessInfo.processInfo.environment
        return env["SWITCHYARD_NO_AUTH"] == "1" && !(env["SWITCHYARD_SOCKET"] ?? "").isEmpty
    }

    func authenticate(reason: String) async throws {
        if Self.bypassed { return }
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            throw CoreError.rpc(code: -1, message: error?.localizedDescription ?? "This Mac cannot authenticate you.")
        }
        do {
            let ok = try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
            if !ok { throw CoreError.cancelledByUser }
        } catch let e as LAError where e.code == .userCancel || e.code == .appCancel || e.code == .systemCancel {
            throw CoreError.cancelledByUser
        }
    }
}

enum NotificationAction: Sendable {
    case open(sessionId: String?, kind: NoticeKind)
    case decide(sessionId: String, decision: ApprovalDecision)
}

/// Native notifications. They remove themselves after five seconds; the menu bar item keeps the count.
final class SystemNotifier: NSObject, Notifying, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private let enabled: Bool
    private let handler: @Sendable (NotificationAction) -> Void
    private static let approvalCategory = "switchyard.approval"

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
        let allow = UNNotificationAction(identifier: "allow", title: "Allow once")
        let deny = UNNotificationAction(identifier: "deny", title: "Deny", options: [.destructive])
        center.setNotificationCategories([UNNotificationCategory(identifier: Self.approvalCategory, actions: [allow, deny], intentIdentifiers: [])])
        center.requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    func post(kind: NoticeKind, title: String, body: String, sessionId: String?) {
        guard enabled else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        if kind == .approvalNeeded { content.categoryIdentifier = Self.approvalCategory }
        content.userInfo = ["kind": kind.rawValue, "session_id": sessionId ?? ""]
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
        switch response.actionIdentifier {
        case "allow": if let sid { handler(.decide(sessionId: sid, decision: .once)) }
        case "deny": if let sid { handler(.decide(sessionId: sid, decision: .deny)) }
        default: handler(.open(sessionId: sid, kind: kind))
        }
    }
}

/// Starts the LaunchAgent that the installer registered; the app never installs or runs Core itself.
enum CoreLauncher {
    static let label = "com.rcsslabs.switchyard.core"

    /// Returns nil on success, otherwise the error text from launchctl.
    static func kickstart() async -> String? {
        await withCheckedContinuation { cont in
            DispatchQueue.global().async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/bin/launchctl")
                p.arguments = ["kickstart", "gui/\(getuid())/\(label)"]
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
