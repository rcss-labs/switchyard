import SwiftUI
import SwitchyardKit

/// The side menu of Settings, as in the KDE app: the title, then a row for each page.
struct SettingsMenu: View {
    let pages: [SettingsPage]
    let chosen: SettingsPage
    let unsaved: (SettingsPage) -> Bool
    let select: (SettingsPage) -> Void

    @FocusState private var focused: Bool
    /// The ring is for the keyboard: a row that was clicked has none.
    @State private var clicked = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                Text("Settings").font(.system(size: 20, weight: .semibold)).accessibilityAddTraits(.isHeader)
                    .padding(.leading, 10).frame(height: 44)
                ForEach(pages) { page in
                    SettingsMenuRow(page: page, chosen: page == chosen, unsaved: unsaved(page), ring: page == chosen && focused && !clicked) {
                        clicked = true
                        focused = true
                        select(page)
                    }
                }
            }
            .padding(12)
            .focusable()
            .focused($focused)
            .focusEffectDisabled()
            .onMoveCommand { direction in
                guard direction == .up || direction == .down else { return }
                clicked = false
                select(chosen.moved(by: direction == .up ? -1 : 1, in: pages))
            }
            .onChange(of: focused) { _, on in if !on { clicked = false } }
        }
    }
}

private struct SettingsMenuRow: View {
    let page: SettingsPage
    let chosen: Bool
    let unsaved: Bool
    let ring: Bool
    let choose: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: choose) {
            HStack(spacing: 10) {
                Image(systemName: page.symbol).frame(width: 18).foregroundStyle(chosen ? Brand.ink : Brand.quietInk)
                Text(page.rawValue).fontWeight(chosen ? .semibold : .regular).foregroundStyle(Brand.ink).lineLimit(1)
                Spacer(minLength: 4)
                if unsaved {
                    Text(verbatim: "•").fontWeight(.semibold).foregroundStyle(Brand.ink)
                        .frame(minWidth: 22, minHeight: 20).background(Capsule().fill(Brand.menuPick))
                }
            }
            .padding(.leading, 10).padding(.trailing, 8).frame(height: 32)
            .background(RoundedRectangle(cornerRadius: 6).fill(chosen ? Brand.menuPick : hovered ? Brand.menuHover : .clear))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Brand.focusRing, lineWidth: ring ? 2 : 0))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel(unsaved ? "\(page.rawValue), not saved" : page.rawValue)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

private extension SettingsPage {
    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .sources: "tray"
        case .agents: "terminal"
        case .repositories: "arrow.triangle.branch"
        case .credentials: "lock"
        case .hosts: "server.rack"
        case .finish: "checkmark.circle"
        case .templates: "doc.badge.plus"
        case .obsidian: "square.and.pencil"
        case .disk: "internaldrive"
        }
    }
}

/// The name of a page, one line under it, and its buttons at the right.
struct SettingsHeading<Actions: View>: View {
    let title: String
    let sub: String
    @ViewBuilder var actions: () -> Actions

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.system(size: 17, weight: .semibold)).accessibilityAddTraits(.isHeader)
                Text(sub).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            actions()
        }
    }
}

/// A page of Settings: one centred column of cards, at most 720 wide, under its heading if it has one.
struct SettingsColumn<Actions: View, Content: View>: View {
    var heading: String?
    var sub: String
    @ViewBuilder var actions: () -> Actions
    @ViewBuilder var content: () -> Content

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                if let heading { SettingsHeading(title: heading, sub: sub, actions: actions).padding(.horizontal, 20).padding(.top, 20) }
                Form(content: content).formStyle(.grouped).scrollDisabled(true).scrollContentBackground(.hidden)
            }
            .frame(maxWidth: 720).frame(maxWidth: .infinity)
        }
    }
}

extension SettingsColumn where Actions == EmptyView {
    init(heading: String? = nil, sub: String = "", @ViewBuilder content: @escaping () -> Content) {
        self.init(heading: heading, sub: sub, actions: { EmptyView() }, content: content)
    }
}

/// What a list says while it has no rows.
struct SettingsEmptyNote: View {
    let title: String
    let message: String

    var body: some View {
        VStack(spacing: 4) {
            Text(title).fontWeight(.medium)
            Text(message).font(.callout).foregroundStyle(Brand.quietInk).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity).padding(.vertical, 12)
    }
}

/// The bar at the foot of a page, shown only while it has something to say.
struct SaveBar: View {
    let state: SaveBarState
    let saving: Bool
    let canSave: Bool
    let save: () -> Void
    let discard: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            Brand.line.frame(height: 1)
            HStack(spacing: 8) {
                Group {
                    if state.bad { ProblemLine(text: state.text).textSelection(.enabled) }
                    else { Text(state.text).foregroundStyle(Brand.quietInk) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Button("Discard", action: discard).disabled(saving)
                Button(action: save) { HStack { if saving { ProgressView().controlSize(.small) }; Text(saving ? "Saving…" : "Save") } }
                    .buttonStyle(SignalButtonStyle()).disabled(!canSave || saving)
                    .keyboardShortcut("s")
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
        }
        .background(Brand.side)
    }
}
