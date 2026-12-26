import Foundation
import Observation

/// The pages of Settings, in the order of the side menu. The raw value is the name that is shown and stored.
public enum SettingsPage: String, CaseIterable, Identifiable, Hashable, Sendable {
    case general = "General", sources = "Sources", agents = "Agents", repositories = "Repositories"
    case credentials = "Credentials", hosts = "Hosts", finish = "Finishing work", templates = "Templates"
    case obsidian = "Obsidian export", disk = "Disk"

    public var id: String { rawValue }

    /// Templates and Disk are not offered by a Core that cannot do them; `templates` is nil until Core has answered.
    public static func shown(templates: Bool?, disk: Bool) -> [SettingsPage] {
        allCases.filter { ($0 != .templates || templates != false) && ($0 != .disk || disk) }
    }

    /// The page a stored name opens. Also a name from before a page was renamed.
    public static func chosen(_ name: String, templates: Bool?, disk: Bool) -> SettingsPage {
        let page = name == "Finish defaults" ? .finish : SettingsPage(rawValue: name) ?? .general
        return shown(templates: templates, disk: disk).contains(page) ? page : .general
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

/// The unsaved edits of the settings pages.
@MainActor @Observable public final class SettingsDrafts {
    /// `draft` was made from `base`, the settings as they were then.
    private struct Edit { var draft, base: CoreSettings }
    private var edits: [SettingsPage: Edit] = [:]
    /// Typed into the AWS card and not left yet. An amount that is none keeps the page from being saved.
    public var awsAmount: String?
    public var awsRegions: String?

    public init() {}

    public func draft(_ page: SettingsPage, stored: CoreSettings) -> CoreSettings { edits[page]?.draft ?? stored }

    public func edit(_ page: SettingsPage, _ draft: CoreSettings, stored: CoreSettings) {
        edits[page] = Edit(draft: draft, base: edits[page]?.base ?? stored)
    }

    /// Settings changed elsewhere (a connect, a disconnect, another app) reach the draft; what was edited here stays.
    public func follow(_ page: SettingsPage, stored: CoreSettings) {
        guard let edit = edits[page], edit.base != stored else { return }
        edits[page] = Edit(draft: edit.draft.rebased(from: edit.base, onto: stored), base: stored)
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

    public func bar(_ page: SettingsPage, stored: CoreSettings, saving: Bool, error: String?) -> SaveBarState? {
        SaveBarState(unsaved: differs(page, stored: stored), saving: saving, blocked: whyBlocked(page), error: error)
    }

    public func revert(_ page: SettingsPage) {
        edits[page] = nil
        if page == .sources { (awsAmount, awsRegions) = (nil, nil) }
    }
}

extension AppStore {
    /// Whether the menu shows a dot at this page. Templates keeps its own drafts.
    public func hasUnsaved(_ page: SettingsPage, _ drafts: SettingsDrafts) -> Bool {
        page == .templates ? templates.rows.contains { $0.unsaved } : drafts.isUnsaved(page, stored: settings)
    }
}
