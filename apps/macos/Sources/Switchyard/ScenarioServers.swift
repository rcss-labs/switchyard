import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of the Servers panel, against the fake Core with --servers --direct. scripts/shoot-inbox.sh runs it with
/// SCENARIO=servers. The window lies outside every screen; every machine and password is invented.
@MainActor
enum ServersTour {
    static func run(model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.0) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded || !store.servers.supported { await wait(0.1) }

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1440, height: 900), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1440, height: 900))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        func shot(_ name: String) async {
            await wait(1.4)
            Snapshotter.shootWithPopovers(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }
        func panel(_ agent: String, _ name: String) async {
            store.open(agent: agent, panel: .servers)
            await shot(name)
        }
        /// The form over the panel of `agent`: new, or of the server called `editing`.
        func form(_ name: String, _ agent: String, editing: String? = nil, _ fill: (inout ServerDraft) -> Void = { _ in }) async {
            store.open(agent: agent, panel: .servers)
            await wait()
            if let server = store.servers.of(agent)?.servers.first(where: { $0.name == editing }) { store.servers.edit(server, of: agent) }
            else { store.servers.add(to: agent) }
            if let editor = store.servers.editor { fill(&editor.draft) }
            await shot(name)
            store.servers.closeEditor()
            await wait(0.6)
        }
        /// The form "Add database" over the agent with databases, or of the one called `editing`.
        func databaseForm(_ name: String, editing: String? = nil, _ fill: @MainActor (DatabaseEditor) -> Void = { _ in }) async {
            store.open(agent: "pg1", panel: .servers)
            await wait()
            if let server = store.servers.of("pg1")?.servers.first(where: { $0.name == editing }) { store.servers.edit(server, of: "pg1") }
            else { store.servers.addDatabase(to: "pg1") }
            if let editor = store.servers.databaseEditor { fill(editor) }
            await shot(name)
            store.servers.closeEditor()
            await wait(0.6)
        }
        func orders(_ editor: DatabaseEditor) {
            editor.draft.name = "stock"; editor.draft.address = "stock.internal"; editor.draft.database = "shop"
            editor.draft.user = "agent_ro"; editor.draft.secret = "invented"; editor.draft.hide = "email, phone, *name*"
            editor.draft.through = "sv-jump"; editor.draft.certificate = "ca"
            editor.draft.chooseCa(name: "global-bundle.pem", data: Data("invented".utf8))
        }
        func rds(_ editor: DatabaseEditor) {
            editor.draft.name = "billing2"; editor.draft.address = "billing.cluster.eu-west-1.rds.amazonaws.com"
            editor.draft.database = "billing"; editor.draft.user = "agent_ro"
            editor.draft.auth = "aws_sso"; editor.draft.profile = "admin"; editor.draft.region = "eu-west-1"
        }
        func filled(_ draft: inout ServerDraft) {
            draft.name = "db1"; draft.address = "db1.example"; draft.user = "deploy"; draft.secret = "invented"
        }

        await panel("s4", "servers-none")
        await panel("s1", "servers-list")
        await panel("s3", "servers-changed-key")
        await panel("s2", "servers-rdp-without-program")
        await panel("h1", "servers-on-a-host")
        await panel("s6", "servers-finished")
        await form("form-password", "s1") { filled(&$0) }
        await form("form-key-file", "s1") { filled(&$0); $0.auth = "key_file"; $0.keyFile = "~/.ssh/id_deploy" }
        await form("form-own-ssh", "s1") { filled(&$0); $0.auth = "own" }
        await form("form-rdp-password", "s1") { filled(&$0); $0.setProtocol("rdp"); $0.name = "win-desk"; $0.user = "CORP\\pavel" }
        await form("form-rdp-asks", "s1") { filled(&$0); $0.setProtocol("rdp"); $0.auth = "own" }
        await form("form-saved-password", "s1", editing: "db1")
        await form("form-on-a-host", "h1", editing: "ci-runner")
        await form("form-replace-left-empty", "s1", editing: "db1") { $0.replaceSecret() }
        await panel("pg1", "databases-list")
        await databaseForm("form-database-password", orders)
        await databaseForm("form-database-aws", rds)
        await databaseForm("form-database-saved", editing: "orders")
        // The sheet is as tall as the window lets it be: the lower fields and the text to copy need a tall one.
        window.setContentSize(NSSize(width: 1440, height: 1500))
        await databaseForm("form-database-password-tall", orders)
        await databaseForm("form-database-aws-tall", rds)
        await databaseForm("form-database-howto") { orders($0); $0.showsHowto = true }
        window.setContentSize(NSSize(width: 1440, height: 900))
        // The question before a changed key is accepted.
        store.open(agent: "s3", panel: .servers)
        await wait(1.6)
        if let server = store.servers.of("s3")?.servers.first(where: \.keyChanged) {
            await store.servers.acceptShown(server, of: "s3")
            await shot("servers-accept-question")
            store.servers.questionEnded()
            await wait(0.6)
        }
        // Refused: the name is taken.
        store.open(agent: "s1", panel: .servers)
        await wait()
        store.servers.add(to: "s1")
        if let editor = store.servers.editor {
            filled(&editor.draft)
            await store.servers.save(editor)
            await shot("form-name-taken")
            store.servers.closeEditor()
            await wait(0.6)
        }
        // A new server: saved, tried, and its key to accept.
        store.servers.add(to: "s1")
        if let editor = store.servers.editor {
            filled(&editor.draft)
            editor.draft.name = "db2-with-a-name-of-forty-letters-to-wrap"
            editor.draft.address = "2001:db8:85a3::8a2e:370:7334"
            await store.servers.save(editor)
            window.setContentSize(NSSize(width: 1440, height: 1400))
            await shot("servers-new-key-tall")
        }
        window.setContentSize(NSSize(width: 960, height: 600))
        await panel("s1", "small-servers-list")
        await panel("s3", "small-servers-changed-key")
        await form("small-form-key-file", "s1") { filled(&$0); $0.auth = "key_file"; $0.keyFile = "~/.ssh/id_deploy" }
        await panel("pg1", "small-databases-list")
        await databaseForm("small-form-database-password", orders)
        await databaseForm("small-form-database-aws", rds)
        await model.terminals.endAll()
        exit(0)
    }
}
