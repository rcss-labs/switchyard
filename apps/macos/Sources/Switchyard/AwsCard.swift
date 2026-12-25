import AppKit
import SwiftUI
import SwitchyardKit

/// The AWS card under Settings, Sources. Not shown for a Core without the capability. It edits the page's draft,
/// which "Save" sends, as the other cards do.
struct AwsCardSection: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    /// What is typed as the amount and as the regions, until the field is left. Held with the page's draft.
    @Binding var typedAmount: String?
    @Binding var typedRegions: String?

    var body: some View {
        if store.aws.supported {
            ConnectorCardSection(service: .aws, awsChoices: draft.aws,
                                 awsBlocked: typedAmount.map { AwsAmount.parse($0) == nil } ?? false) {
                AwsOptions(draft: $draft, typedAmount: $typedAmount, typedRegions: $typedRegions)
            }
        }
    }
}

private struct AwsOptions: View {
    private enum Field { case regions, amount }

    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @Binding var typedAmount: String?
    @Binding var typedRegions: String?
    @FocusState private var focused: Field?

    private var aws: Binding<AwsSettings> {
        Binding(get: { draft.aws ?? AwsSettings() },
                set: { if $0 != (draft.aws ?? AwsSettings()) { draft.aws = $0 } })
    }
    private var profiles: [AwsProfile] {
        aws.wrappedValue.shown(store.aws.profiles?.profiles ?? [], saved: store.settings.aws ?? AwsSettings())
    }
    private var places: AwsCommandPlaces {
        let status = store.connector(ConnectorService.aws.rawValue)
        let top = store.aws.failure.flatMap { status?.state != .connected ? $0.command : nil }
            ?? (status?.state == .refused ? status?.command : nil)
        return AwsCommandPlaces(profiles: profiles, card: top)
    }
    private var refused: Bool { typedAmount.map { AwsAmount.parse($0) == nil } ?? false }

    var body: some View {
        connecting
        if store.aws.unanswered {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                ProblemLine(text: AwsWords.unanswered)
                Button(AwsWords.tryAgain) { Task { await store.aws.load() } }.controlSize(.small).fixedSize()
                    .accessibilityLabel("\(AwsWords.tryAgain): read the AWS profiles")
            }
        }
        // Read again each time the card is opened.
        heading(AwsWords.profiles).task { await store.aws.load() }
        profileRows
        quiet(AwsWords.only)

        heading(AwsWords.regions)
        VStack(alignment: .leading, spacing: 4) {
            TextField(AwsWords.regions, text: regions, prompt: Text(AwsWords.regionsPrompt))
                .labelsHidden().textFieldStyle(.roundedBorder).focused($focused, equals: .regions)
                .accessibilityLabel(AwsWords.regions).accessibilityHint(AwsWords.regionsHint)
            quiet(AwsWords.regionsHint)
        }

        Toggle(isOn: aws.alarms) { heading(AwsWords.alarms) }
        field(AwsWords.tag, text: aws.tagKey)
        field(AwsWords.value, text: aws.tagValue, prompt: AwsWords.anyValue)
        if aws.wrappedValue.tagKey.isEmpty { ProblemLine(text: AwsWords.setATag, symbol: "info.circle", ink: Brand.quietInk) }
        if let list = store.aws.profiles { quiet(AwsWords.checked(roundSeconds: list.roundSeconds)) }

        Toggle(isOn: aws.costs) { heading(AwsWords.costs) }
        checkWith
        amount
        if let list = store.aws.profiles {
            quiet(AwsWords.costs(perMonth: list.costPerMonthUsd, next: list.nextCostCheck))
        }
    }

    /// Why "Connect" did not connect, and what the owner can run. No row when there is nothing to say.
    @ViewBuilder private var connecting: some View {
        let status = store.connector(ConnectorService.aws.rawValue)
        if store.aws.connecting {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Asking AWS…").foregroundStyle(Brand.quietInk)
                Spacer(minLength: 8)
                Button("Cancel") { store.aws.cancelConnect() }.accessibilityLabel("Cancel connecting AWS")
            }
        }
        if let failure = store.aws.failure, status?.state != .connected {
            VStack(alignment: .leading, spacing: 6) {
                ProblemLine(text: failure.words)
                if let command = places.card { AwsCommand(command: command) }
            }
        } else if let command = places.card {
            AwsCommand(command: command)
        }
    }

    @ViewBuilder private var profileRows: some View {
        if store.aws.profiles == nil && !store.aws.unanswered {
            HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking Core…").foregroundStyle(Brand.quietInk) }
        } else if store.aws.profiles != nil && profiles.isEmpty {
            // The command in it is set as code.
            Text(LocalizedStringKey(AwsWords.noProfile)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        let places = places
        ForEach(profiles) { profile in
            let same = aws.wrappedValue.sameAccount(as: profile, among: profiles).map(AwsWords.sameAccount)
            VStack(alignment: .leading, spacing: 6) {
                Toggle(isOn: Binding(get: { profile.on },
                                     set: { on in change { $0.turn(profile.name, on: on, among: profiles) } })) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: profile.name).lineLimit(2).truncationMode(.middle).help(profile.name)
                        Text(verbatim: AwsWords.account(profile.accountId)).font(.caption.monospaced()).foregroundStyle(Brand.quietInk)
                            .help(profile.accountId)
                        if let same { Text(verbatim: same).font(.caption).foregroundStyle(Brand.quietInk).lineLimit(2).help(same) }
                    }
                }
                .accessibilityLabel(["Profile \(profile.name)", "account \(profile.accountId)", same].compactMap { $0 }.joined(separator: ", "))
                if let problem = profile.problem {
                    ProblemLine(text: problem)
                    if let command = places.profiles[profile.name] { AwsCommand(command: command) }
                }
            }
        }
    }

    @ViewBuilder private var checkWith: some View {
        let on = profiles.filter(\.on)
        VStack(alignment: .leading, spacing: 6) {
            Text(AwsWords.checkWith).accessibilityAddTraits(.isHeader)
            if aws.wrappedValue.costsUnchecked(among: profiles) { ProblemLine(text: AwsWords.noneOn) }
            ForEach(on) { profile in
                let asked = aws.wrappedValue.asksCosts(profile.name, among: profiles)
                Toggle(isOn: Binding(get: { asked }, set: { ask in change { $0.askCosts(profile.name, ask, among: profiles) } })) {
                    Text(verbatim: profile.name).lineLimit(2).truncationMode(.middle).help(profile.name)
                }
                .toggleStyle(.checkbox)
                .disabled(asked && !aws.wrappedValue.canStopAsking(profile.name, among: profiles))
                .accessibilityLabel("Check costs with \(profile.name)")
            }
            quiet(AwsWords.management)
            quiet(AwsWords.noMonitor)
            Link(destination: AwsWords.monitorPage) { Label(AwsWords.monitorTitle, systemImage: "arrow.up.right.square") }
                .font(.callout).foregroundStyle(Brand.orangeText)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var amount: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(AwsWords.from).accessibilityHidden(true)
                Spacer(minLength: 8)
                Text(verbatim: "$").foregroundStyle(Brand.quietInk).accessibilityHidden(true)
                TextField(AwsWords.from, text: amountText).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.trailing).frame(width: 110)
                    .focused($focused, equals: .amount)
                    .accessibilityLabel("\(AwsWords.from), in US dollars\(refused ? ". \(AwsAmount.refusal)" : "")")
            }
            if refused { ProblemLine(text: AwsAmount.refusal) }
        }
        // A field that was left shows what is stored.
        .onChange(of: focused) { old, _ in
            if old == .amount, !refused { typedAmount = nil }
            if old == .regions { typedRegions = nil }
        }
        .onChange(of: refused) { was, now in if was && !now { store.aws.clearFailure() } }
    }

    private var amountText: Binding<String> {
        Binding(get: { typedAmount ?? AwsAmount.text(aws.wrappedValue.costMinUsd) },
                set: { text in
                    typedAmount = text
                    if let amount = AwsAmount.parse(text) { aws.wrappedValue.costMinUsd = amount }
                })
    }

    private var regions: Binding<String> {
        Binding(get: { typedRegions ?? aws.wrappedValue.regions.joined(separator: ", ") },
                set: { text in
                    typedRegions = text
                    aws.wrappedValue.regions = AwsWords.regions(text)
                })
    }

    private func change(_ edit: (inout AwsSettings) -> Void) {
        var new = aws.wrappedValue
        edit(&new)
        aws.wrappedValue = new
    }

    private func field(_ title: String, text: Binding<String>, prompt: String? = nil) -> some View {
        HStack(spacing: 6) {
            Text(title).accessibilityHidden(true)
            Spacer(minLength: 8)
            TextField(title, text: text, prompt: prompt.map { Text($0) }).labelsHidden()
                .textFieldStyle(.roundedBorder).frame(maxWidth: 260).accessibilityLabel(title)
        }
    }

    private func heading(_ title: String) -> some View {
        Text(title).font(.headline).accessibilityAddTraits(.isHeader)
    }

    private func quiet(_ words: String) -> some View {
        Text(verbatim: words).font(.caption).foregroundStyle(Brand.quietInk)
            .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A command the owner runs himself, with the button that copies it. Switchyard never runs it.
struct AwsCommand: View {
    let command: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: command).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                .lineLimit(3).help(command)
            Spacer(minLength: 8)
            CopyCommandButton(command: command)
        }
    }
}

struct CopyCommandButton: View {
    let command: String

    var body: some View {
        Button(AwsWords.copyCommand) {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(command, forType: .string)
        }
        .controlSize(.small).fixedSize()
        .accessibilityLabel("\(AwsWords.copyCommand): \(command)")
    }
}
