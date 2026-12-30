import Foundation
import Observation

/// The pages of Settings, in the order of the side menu. The raw value is the name that is shown and stored.
public enum SettingsPage: String, CaseIterable, Identifiable, Hashable, Sendable {
    case general = "General", sources = "Sources", agents = "Agents", repositories = "Repositories"
    case connections = "Connections", credentials = "Credentials", hosts = "Hosts", finish = "Finishing work", templates = "Templates"
    case obsidian = "Obsidian export", telemetry = "Telemetry", disk = "Disk"

    public var id: String { rawValue }

    /// Templates, Telemetry and Disk are not offered by a Core that cannot do them; `templates` is nil until Core has answered.
    public static func shown(templates: Bool?, disk: Bool, telemetry: Bool = false, connections: Bool = false) -> [SettingsPage] {
        allCases.filter {
            ($0 != .templates || templates != false) && ($0 != .disk || disk) && ($0 != .telemetry || telemetry) && ($0 != .connections || connections)
        }
    }

    /// The page a stored name opens. Also a name from before a page was renamed.
    public static func chosen(_ name: String, templates: Bool?, disk: Bool, telemetry: Bool = false, connections: Bool = false) -> SettingsPage {
        let page = name == "Finish defaults" ? .finish : SettingsPage(rawValue: name) ?? .general
        return shown(templates: templates, disk: disk, telemetry: telemetry, connections: connections).contains(page) ? page : .general
    }

    /// The page `by` rows further down the menu, or the last one in that direction.
    public func moved(by: Int, in pages: [SettingsPage]) -> SettingsPage {
        guard let at = pages.firstIndex(of: self) else { return self }
        return pages[min(max(at + by, 0), pages.count - 1)]
    }
}

/// What the bar at the foot of a page says. There is no bar while there is nothing to say.
public struct SaveBarState: Equatable, Sendable {
    public let text: String
    public let bad: Bool

    public init(text: String, bad: Bool) { (self.text, self.bad) = (text, bad) }

    public init?(unsaved: Bool, saving: Bool, blocked: String?, error: String?) {
        if saving { self.init(text: "Saving…", bad: false) }
        else if let problem = blocked ?? error { self.init(text: problem, bad: true) }
        else if unsaved { self.init(text: "You have unsaved changes", bad: false) }
        else { return nil }
    }
}

/// The unsaved edits of the settings pages. The store keeps them: another screen must not drop them.
@MainActor @Observable public final class SettingsDrafts {
    /// `draft` was made from `base`, the settings as they were then.
    private struct Edit { var draft, base: CoreSettings }
    private var edits: [SettingsPage: Edit] = [:]
    private var saving: Set<SettingsPage> = []
    /// Why Core refused the last save of a page.
    private var errors: [SettingsPage: String] = [:]
    /// Typed into the AWS card and not left yet. An amount that is none keeps the page from being saved.
    public var awsAmount: String?
    public var awsRegions: String?

    public init() {}

    public func draft(_ page: SettingsPage, stored: CoreSettings) -> CoreSettings { edits[page]?.draft ?? stored }

    public func edit(_ page: SettingsPage, _ draft: CoreSettings, stored: CoreSettings) {
        edits[page] = Edit(draft: draft, base: edits[page]?.base ?? stored)
        // Undone by hand: what was refused is not asked for any more.
        if !differs(page, stored: stored) { errors[page] = nil }
    }

    /// Settings changed elsewhere (a connect, a disconnect, another app) reach the draft; what was edited here stays.
    /// Not while the page is saved: what is typed then is measured against what was sent.
    public func follow(_ page: SettingsPage, stored: CoreSettings) {
        guard !saving.contains(page), let edit = edits[page], edit.base != stored else { return }
        edits[page] = Edit(draft: edit.draft.rebased(from: edit.base, onto: stored), base: stored)
        if !differs(page, stored: stored) { errors[page] = nil }
    }

    /// Why "Save" is off.
    public func whyBlocked(_ page: SettingsPage) -> String? { page == .sources ? AwsAmount.whyNotSaved(awsAmount) : nil }

    /// Whether "Save" would change anything. Also for a page that is not shown and has not followed the settings.
    public func differs(_ page: SettingsPage, stored: CoreSettings) -> Bool {
        guard let edit = edits[page] else { return false }
        return edit.draft.rebased(from: edit.base, onto: stored) != stored
    }

    /// What earns the page a dot in the menu.
    public func isUnsaved(_ page: SettingsPage, stored: CoreSettings) -> Bool {
        differs(page, stored: stored) || whyBlocked(page) != nil
    }

    public func isSaving(_ page: SettingsPage) -> Bool { saving.contains(page) }

    public func canSave(_ page: SettingsPage, stored: CoreSettings) -> Bool {
        differs(page, stored: stored) && whyBlocked(page) == nil && !saving.contains(page)
    }

    public func bar(_ page: SettingsPage, stored: CoreSettings) -> SaveBarState? {
        SaveBarState(unsaved: differs(page, stored: stored), saving: saving.contains(page), blocked: whyBlocked(page), error: errors[page])
    }

    public func revert(_ page: SettingsPage) {
        edits[page] = nil
        errors[page] = nil
        if page == .sources { (awsAmount, awsRegions) = (nil, nil) }
    }

    /// Sends the page with `send`, which answers with the settings as they are stored now, or with why not.
    fileprivate func save(_ page: SettingsPage, stored: CoreSettings,
                          send: (CoreSettings) async -> (stored: CoreSettings, refusal: String?)) async {
        guard saving.insert(page).inserted else { return }
        defer { saving.remove(page) }
        errors[page] = nil
        let sent = draft(page, stored: stored), typed = (amount: awsAmount, regions: awsRegions)
        let answer = await send(sent)
        if let refusal = answer.refusal {
            errors[page] = refusal
            // What changed while it was on its way was not followed: else the next save sends the old value back.
            if let edit = edits[page] { edits[page] = Edit(draft: edit.draft.rebased(from: edit.base, onto: answer.stored), base: answer.stored) }
            return
        }
        // What was typed while it was on its way is still to be saved.
        if let later = edits[page]?.draft, later != sent {
            edits[page] = Edit(draft: later.rebased(from: sent, onto: answer.stored), base: answer.stored)
        } else {
            edits[page] = nil
        }
        guard page == .sources else { return }
        if awsAmount == typed.amount { awsAmount = nil }
        if awsRegions == typed.regions { awsRegions = nil }
    }
}

extension AppStore {
    /// Whether the menu shows a dot at this page. Templates keeps its own drafts.
    public func hasUnsaved(_ page: SettingsPage) -> Bool {
        page == .templates ? templates.rows.contains { $0.unsaved } : settingsDrafts.isUnsaved(page, stored: settings)
    }

    /// "Save" of a page. A refusal stays with the page.
    public func save(_ page: SettingsPage) async {
        await settingsDrafts.save(page, stored: settings) { sent in
            if await saveSettings(sent) { return (settings, nil) }
            // Switching telemetry off must not depend on a typed address Core refuses: the stored one is kept.
            // While it is off already the address stays in the field, with Core's reason.
            if page == .telemetry, settings.telemetry?.on == true, sent.telemetry?.on == false, let refusal = settingsError,
               TelemetryPageModel.addressProblem(SaveBarState(text: refusal, bad: true)) != nil {
                var kept = sent
                kept.telemetry?.endpoint = TelemetryPageModel.draft(of: settings).endpoint
                if await saveSettings(kept) {
                    if toast?.message == refusal { toast = nil }
                    return (settings, "Switched off. The address was not saved.")
                }
            }
            defer { settingsError = nil }
            return (settings, settingsError ?? "The settings could not be saved.")
        }
    }

    /// Settings at one page. The page is kept where the app reads which one is open.
    public func openSettings(_ page: SettingsPage, in defaults: UserDefaults = .standard) {
        defaults.set(page.rawValue, forKey: "settings.pane")
        route = .settings
    }
}

extension TemplatesModel {
    private func nameless(_ key: String) -> Bool { shown(key)?.name.trimmingCharacters(in: .whitespaces).isEmpty == true }

    public func canSave(_ key: String) -> Bool { isUnsaved(key) && !nameless(key) && !saving.contains(key) }

    public func bar(_ key: String) -> SaveBarState? {
        SaveBarState(unsaved: isUnsaved(key), saving: saving.contains(key),
                     blocked: isUnsaved(key) && nameless(key) ? "Give the template a name to save it." : nil, error: problem)
    }
}
