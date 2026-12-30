import SwiftUI
import SwitchyardKit

/// The side menu of Settings, as in the KDE app: the title, then a row for each page.
struct SettingsMenu: View {
    let pages: [SettingsPage]
    let chosen: SettingsPage
    let unsaved: (SettingsPage) -> Bool
    let select: (SettingsPage) -> Void

    @FocusState private var focused: Bool
    /// The ring is for the keyboard: after Tab or an arrow key, not after a click or when the page opens.
    @State private var byKeyboard = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                Text("Settings").font(.system(size: 20, weight: .semibold)).accessibilityAddTraits(.isHeader)
                    .padding(.leading, 8).frame(height: 44)
                ForEach(pages) { page in
                    SettingsMenuRow(page: page, chosen: page == chosen, unsaved: unsaved(page), ring: page == chosen && focused && byKeyboard) {
                        byKeyboard = false
                        focused = true
                        select(page)
                    }
                }
            }
            .padding(8)
            .focusable()
            .focused($focused)
            .focusEffectDisabled()
            .onMoveCommand { direction in
                guard direction == .up || direction == .down else { return }
                byKeyboard = true
                select(chosen.moved(by: direction == .up ? -1 : 1, in: pages))
            }
            .onChange(of: focused) { _, on in byKeyboard = on && NSApp.currentEvent?.type == .keyDown && NSApp.currentEvent?.keyCode == 48 }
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
            HStack(spacing: 8) {
                Image(systemName: page.symbol).frame(width: 18).foregroundStyle(chosen ? Brand.ink : Brand.quietInk)
                Text(page.rawValue).fontWeight(chosen ? .semibold : .regular).foregroundStyle(Brand.ink).lineLimit(1).minimumScaleFactor(0.85)
                Spacer(minLength: 0)
                if unsaved {
                    Text(verbatim: "•").fontWeight(.semibold).foregroundStyle(Brand.ink)
                        .frame(minWidth: 18, minHeight: 20).background(Capsule().fill(Brand.menuPick))
                }
            }
            .padding(.leading, 8).padding(.trailing, 6).frame(height: 32)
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
        case .connections: "cylinder.split.1x2"
        case .credentials: "lock"
        case .hosts: "server.rack"
        case .finish: "checkmark.circle"
        case .templates: "doc.badge.plus"
        case .obsidian: "square.and.pencil"
        case .telemetry: "chart.xyaxis.line"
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
        SettingsScroll {
            VStack(spacing: 0) {
                if let heading { SettingsHeading(title: heading, sub: sub, actions: actions).padding(.horizontal, 20).padding(.top, 20) }
                Form(content: content).formStyle(.grouped).scrollDisabled(true).scrollContentBackground(.hidden)
            }
        }
    }
}

/// The scrolling column of a page. It is centred in the whole width, so that a page long enough for a scroller,
/// which takes width where scrollers are always shown, stands where the others do.
struct SettingsScroll<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        GeometryReader { space in
            ScrollView {
                content().frame(maxWidth: 720)
                    .padding(.leading, max(0, (space.size.width - 720) / 2))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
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
                    if state.bad { Label(state.text, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.problemInk) }
                    else { Text(state.text).foregroundStyle(Brand.quietInk) }
                }
                // Never as tall as a long reason asks to be: the window would grow.
                .lineLimit(3).textSelection(.enabled).help(state.text)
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
