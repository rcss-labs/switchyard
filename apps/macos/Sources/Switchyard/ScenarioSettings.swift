import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of every page of Settings, in the usual and in the smallest window, against the fake Core with --copies.
/// scripts/shoot-inbox.sh runs it with SCENARIO=settings. The window lies outside every screen.
@MainActor
enum SettingsTour {
    static func run(model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.2) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded { await wait(0.1) }

        let window = AnySizeWindow(contentRect: NSRect(x: 0, y: 0, width: 1360, height: 860), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1360, height: 860))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        await wait()

        func size(_ width: CGFloat, _ height: CGFloat) async { window.setContentSize(NSSize(width: width, height: height)); await wait(0.8) }
        func shot(_ name: String) async {
            await wait()
            Snapshotter.shoot(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }
        func connected() {
            store.previewConnectors(["jira", "github", "slack", "onepassword", "yumdrake", "yumdrake_agents", "aws"].map {
                ConnectorStatus(name: $0, configured: true, state: .connected, account: "sam-example", place: "acme.example")
            })
        }
        func views<V: NSView>(_ type: V.Type, _ view: NSView) -> [V] { ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { views(type, $0) } }
        /// The whole page from its top, also what the window is too low for.
        func whole(_ name: String) async {
            let pages = window.contentView.map { views(NSScrollView.self, $0) }?.filter { $0.frame.width > 400 } ?? []
            guard let document = pages.compactMap(\.documentView).max(by: { $0.frame.height < $1.frame.height }) else { return }
            Snapshotter.write(document, to: "\(dir)/\(name).png")
        }
        func open(_ page: SettingsPage) async {
            UserDefaults.standard.set(page.rawValue, forKey: "settings.pane")
            store.route = .settings
            await wait()
            // The page asks Core for the cards when it appears, so the made-up states are set after that.
            connected()
            if page == .templates { store.templates.selection = store.templates.list.first?.id }
            await wait(0.5)
        }
        func slug(_ page: SettingsPage) -> String { page.rawValue.lowercased().replacingOccurrences(of: " ", with: "-") }
        /// Typed as the owner would, into the field that shows `value`.
        func type(_ text: String, over value: String) async {
            let fields = window.contentView.map { views(NSTextField.self, $0) }?.filter(\.isEditable) ?? []
            guard let field = fields.first(where: { $0.stringValue == value }), window.makeFirstResponder(field),
                  let editor = window.firstResponder as? NSTextView else { print("no field with \(value)"); return }
            editor.selectAll(nil)
            editor.insertText(text, replacementRange: editor.selectedRange())
            await wait(0.5)
            window.makeFirstResponder(nil)
        }

        for _ in 0..<50 where !store.copies.supported { await wait(0.1) }
        for page in SettingsPage.allCases {
            await open(page)
            await shot(slug(page))
            if [.general, .sources, .agents].contains(page) { await whole("\(slug(page))-whole") }
        }
        // The old stored name.
        UserDefaults.standard.set("Finish defaults", forKey: "settings.pane")
        await shot("old-name-finish-defaults")

        await size(960, 600)
        for page in [SettingsPage.general, .sources, .agents, .repositories, .templates, .credentials, .hosts] {
            await open(page)
            await shot("small-\(slug(page))")
        }

        // Not saved: the bar, the dot, and both still there after a look at another page.
        await open(.general)
        await type("~/not-saved-yet", over: store.settings.scratchRoot)
        await shot("small-general-unsaved")
        await open(.repositories)
        await shot("small-repositories-dot")
        // Kept also across another screen.
        store.route = .inbox
        await wait()
        await open(.general)
        await shot("small-general-after-inbox")
        if let template = store.templates.list.first {
            var changed = template
            changed.name += " (changed)"
            await open(.templates)
            store.templates.edit(changed, as: template.id)
            await shot("small-templates-unsaved")
        }
        await size(1360, 860)
        await open(.general)
        await shot("general-unsaved")
        store.route = .inbox
        await wait()
        await open(.general)
        await shot("general-after-inbox")
        if let template = store.templates.list.first {
            var nameless = template
            nameless.name = ""
            await open(.templates)
            store.templates.edit(nameless, as: template.id)
            await shot("template-without-name")
            await size(960, 600)
            await shot("small-template-without-name")
            await size(1360, 860)
            store.templates.edit(template, as: template.id)
        }
        await open(.templates)
        await shot("templates-unsaved")
        await open(.sources)
        await shot("sources-dots")
        AppQuit.request()
    }
}

/// The screen of the machine that takes the pictures is lower than the usual window.
private final class AnySizeWindow: NSWindow {
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}
