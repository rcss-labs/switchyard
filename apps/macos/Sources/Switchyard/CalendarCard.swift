import AppKit
import SwiftUI
import SwitchyardKit

/// The Google Calendar card under Settings, Sources. Not shown for a Core without the capability. Everything on it is
/// stored at once; the page's "Save" has no part in it.
struct CalendarCardSection: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if store.calendar.supported {
            Section {
                CalendarCardRows()
            } header: {
                Text(CalendarWords.title)
            }
        }
    }
}

private struct CalendarCardRows: View {
    @Environment(AppStore.self) private var store
    @State private var changing = false
    @State private var form = CalendarClientForm()
    @State private var disconnect: ConfirmationQuestion?

    var body: some View {
        // Read again each time the card is opened.
        status.task { await store.calendar.load() }
        if let answer = store.calendar.accounts {
            let card = CalendarCardContent(answer)
            if card.showsSetup || changing { setup(card) } else { client(card) }
            if !card.showsSetup {
                ForEach(card.accounts) { account($0) }
                signIn(card)
                switches
            }
            if card.showsUnverified { quiet(CalendarWords.unverified) }
            if !card.showsSetup { foot }
        }
    }

    @ViewBuilder private var status: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let answer = store.calendar.accounts {
                if CalendarCardContent(answer).connected {
                    Label(CalendarWords.connected, systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                } else {
                    Text(CalendarWords.notConnected).foregroundStyle(Brand.quietInk)
                }
            } else if store.calendar.loadFailure == nil {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking Core…").foregroundStyle(Brand.quietInk) }
            }
            if let failure = store.calendar.loadFailure { ProblemLine(text: failure) }
            if let failure = store.calendar.failure { ProblemLine(text: failure) }
        }
    }

    @ViewBuilder private func setup(_ card: CalendarCardContent) -> some View {
        if card.showsSetup {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(CalendarWords.steps.enumerated()), id: \.offset) { step in
                    Text(verbatim: "\(step.offset + 1). \(step.element)").fixedSize(horizontal: false, vertical: true)
                }
                Link(destination: CalendarWords.cloudPage) { Label(CalendarWords.cloudTitle, systemImage: "arrow.up.right.square") }
                    .font(.callout).foregroundStyle(Brand.orangeText)
            }
        }
        TextField(CalendarWords.clientIdField, text: $form.clientId)
        SecureField(CalendarWords.secretField, text: $form.secret)
        if let hint = form.hint(replacing: !card.showsSetup) { quiet(hint) }
        HStack {
            Spacer()
            if changing { Button("Cancel") { leaveForm() } }
            Button(CalendarWords.save) {
                guard let sent = form.take() else { return }
                Task {
                    let saved = await store.calendar.setClient(id: sent.id, secret: sent.secret)
                    form.answered(saved: saved)
                    if saved { leaveForm() }
                }
            }
            .disabled(!form.canSave || store.calendar.savingClient)
        }
    }

    private func leaveForm() {
        changing = false
        form = CalendarClientForm()
    }

    private func client(_ card: CalendarCardContent) -> some View {
        HStack(spacing: 8) {
            Text(CalendarWords.client)
            Spacer(minLength: 8)
            Text(verbatim: card.clientId).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle).help(card.clientId)
            Button(CalendarWords.change) { form = CalendarClientForm(clientId: card.clientId); changing = true }.controlSize(.small).fixedSize()
        }
    }

    private func account(_ row: CalendarCardContent.Account) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(verbatim: row.account.account).lineLimit(1).truncationMode(.middle).help(row.account.account)
                Spacer(minLength: 8)
                Text(verbatim: row.words).font(.callout).foregroundStyle(row.offersSignIn ? Brand.problemInk : Brand.quietInk)
                if row.offersSignIn {
                    Button(CalendarWords.signIn) { startSignIn() }.controlSize(.small).fixedSize()
                        .disabled(store.calendar.savingClient)
                        .accessibilityLabel("\(CalendarWords.signIn): \(row.account.account)")
                }
                Button(CalendarWords.remove) { Task { await store.calendar.removeAccount(row.account.account) } }
                    .controlSize(.small).fixedSize()
                    .accessibilityLabel("\(CalendarWords.remove) \(row.account.account)")
            }
            if let problem = row.account.problem { ProblemLine(text: problem) }
            ForEach(row.account.calendars) { entry in
                Toggle(isOn: shows(entry, of: row.account.account)) {
                    Text(verbatim: entry.name).lineLimit(1).truncationMode(.middle).help(entry.name)
                }
                .padding(.leading, 16)
            }
        }
    }

    private func shows(_ entry: CalendarEntry, of account: String) -> Binding<Bool> {
        Binding(get: { store.calendar.isOn(entry, of: account) },
                set: { save(.calendar(account: account, id: entry.id, on: $0)) })
    }

    private func save(_ edit: CalendarEdit) { Task { await store.calendar.set(edit) } }

    @ViewBuilder private func signIn(_ card: CalendarCardContent) -> some View {
        switch card.signIn {
        case .waiting:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(CalendarWords.waiting).foregroundStyle(Brand.quietInk)
                Spacer(minLength: 8)
                // Only the app that made the call can cancel it.
                if store.calendar.signingIn { Button("Cancel") { store.calendar.cancelSignIn() } }
            }
        case .failed(let words): ProblemLine(text: words)
        case nil: EmptyView()
        }
        Button(CalendarWords.addAccount) { startSignIn() }.disabled(store.calendar.savingClient)
    }

    private func startSignIn() {
        Task { if let url = await store.calendar.signIn() { NSWorkspace.shared.open(url) } }
    }

    @ViewBuilder private var switches: some View {
        let now = store.calendar.switches
        Toggle(CalendarWords.hold, isOn: Binding(get: { now.hold }, set: { save(.hold($0)) }))
        Toggle(CalendarWords.withoutGuests, isOn: Binding(get: { now.withoutGuests }, set: { save(.withoutGuests($0)) })).padding(.leading, 16)
        Toggle(CalendarWords.focusTime, isOn: Binding(get: { now.focusTime }, set: { save(.focusTime($0)) })).padding(.leading, 16)
        Toggle(isOn: Binding(get: { now.beforeMinutes > 0 }, set: { save(.before($0)) })) {
            HStack {
                Text(CalendarWords.before)
                Spacer(minLength: 8)
                Text(verbatim: "\(now.beforeMinutes > 0 ? now.beforeMinutes : 10) min").foregroundStyle(Brand.quietInk)
            }
        }
    }

    @ViewBuilder private var foot: some View {
        HStack {
            quiet(CalendarWords.checked)
            Button(CalendarWords.disconnect) {
                disconnect = ConfirmationQuestion(title: CalendarWords.disconnectTitle, message: CalendarWords.disconnectMessage, buttons: [
                    ConfirmationButton(title: "Cancel", role: .cancel) {},
                    ConfirmationButton(title: CalendarWords.disconnect, role: .destructive) { Task { await store.calendar.disconnect() } },
                ])
            }
            .fixedSize()
            .disabled(store.calendar.savingClient)
        }
        .confirmation(disconnect, onEnded: { disconnect = nil })
        VStack(alignment: .leading, spacing: 4) {
            quiet(CalendarWords.withdraw)
            Link(CalendarWords.permissionsTitle, destination: CalendarWords.permissionsPage).font(.caption).foregroundStyle(Brand.orangeText)
        }
    }

    private func quiet(_ words: String) -> some View {
        Text(verbatim: words).font(.caption).foregroundStyle(Brand.quietInk)
            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
    }
}
