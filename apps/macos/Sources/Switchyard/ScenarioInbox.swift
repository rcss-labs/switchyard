import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of the whole Inbox window against the fake Core. The window is this run's own and lies outside every
/// screen, so it never takes the keyboard. scripts/shoot-inbox.sh runs it.
@MainActor
enum InboxTour {
    static func run(model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.0) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded { await wait(0.1) }

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1440, height: 900), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []     // the pictures have the size set here, not the size of a long list
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1440, height: 900))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        store.inboxSelection = "i6"
        store.route = .inbox
        await wait()

        /// The scroll view of the detail: the one furthest to the right.
        func detail() -> NSScrollView? {
            func all(_ view: NSView) -> [NSScrollView] { (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(all) }
            return window.contentView.map(all)?.max { a, b in
                a.convert(a.bounds, to: nil).maxX * a.frame.height < b.convert(b.bounds, to: nil).maxX * b.frame.height
            }
        }
        func scroll(to y: CGFloat) async {
            guard let view = detail(), let document = view.documentView else { return }
            let bottom = max(0, document.frame.height - view.contentView.bounds.height + view.contentInsets.bottom)
            view.contentView.scroll(to: NSPoint(x: 0, y: min(y - view.contentInsets.top, bottom)))
            view.reflectScrolledClipView(view.contentView)
            await wait(0.6)
        }
        func shot(_ name: String) async {
            await wait()
            Snapshotter.shoot(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }
        func show(_ id: String, _ name: String, scrolled: [CGFloat] = []) async {
            guard store.sourceItem(id) != nil else { return }
            store.inboxSelection = id
            await shot(name)
            for (n, y) in scrolled.enumerated() {
                await scroll(to: y)
                await shot("\(name)-scrolled\(n + 1)")
            }
        }

        await show("i6", "jira", scrolled: [620, 1300, 5000])
        await show("i7", "pull-request", scrolled: [600, 5000])
        await show("i10", "issue")
        await show("i8", "slack-ready")
        await show("i11", "slack-working")
        await show("i12", "slack-failed")
        await show("i4", "source-not-answering")
        store.sendItemId = "i6"
        await shot("send-to-agent")
        store.sendItemId = nil
        window.setContentSize(NSSize(width: 960, height: 640))
        await show("i6", "narrow-jira", scrolled: [700, 1150])
        await show("i7", "narrow-pull-request", scrolled: [600])
        // Real answers of Core, when somebody put them there (FakeCore --samples).
        for item in store.inbox where item.id.hasPrefix("sample-") {
            window.setContentSize(NSSize(width: 1440, height: 900))
            await show(item.id, item.id, scrolled: [700, 5000])
        }
        // AWS: an alarm and a cost, opened, and the row for an expired login.
        window.setContentSize(NSSize(width: 1440, height: 900))
        await show("i14", "aws-alarm")
        await show("i15", "aws-cost")
        // The picker of sources, all of them, at the narrowest window.
        window.setContentSize(NSSize(width: 960, height: 640))
        await show("i14", "narrow-sources-picker")
        window.setContentSize(NSSize(width: 1440, height: 900))
        if let healthy = store.aws.profiles {
            var expired = healthy
            for i in expired.profiles.indices where expired.profiles[i].name == "staging" {
                expired.profiles[i].problem = "The SSO login is expired."
                expired.profiles[i].command = "aws sso login --profile staging"
            }
            store.aws.preview(expired)
            await show("i14", "aws-expired-login-alarm")
            await show("i15", "aws-expired-login-cost")
            window.setContentSize(NSSize(width: 960, height: 640))
            await show("i14", "narrow-aws-alarm")
            await show("i15", "narrow-aws-cost")
            store.aws.preview(healthy)
        }
        // The other places that show Markdown.
        window.setContentSize(NSSize(width: 1440, height: 900))
        store.open(agent: "s1", panel: .brief)
        await shot("markdown-brief")
        store.open(agent: "s1", panel: .rules)
        await shot("markdown-rules")
        store.route = .extensions
        store.showSkillsSelection = "claude-plugin-typesafe"
        await shot("markdown-skill")
        AppQuit.request()
    }
}
