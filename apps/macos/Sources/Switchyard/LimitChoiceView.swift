import SwiftUI
import SwitchyardKit

/// The limit choice: the switch, and the engines in their order with a tick each and buttons to move them.
/// The same view in the Info tab of an agent and in Settings.
struct LimitChoiceView: View {
    @Environment(AppStore.self) private var store
    /// "Priority" for an agent, "Default priority" in Settings.
    let priority: String
    @Binding var value: OnLimit

    var body: some View {
        let engines = store.engineSwitch
        VStack(alignment: .leading, spacing: 8) {
            Toggle("Switch engine at a limit", isOn: Binding(get: { value.on }, set: { value.on = $0 })).toggleStyle(.switch)
            if value.on {
                ForEach(LimitChoice.givenAway(value, kinds: store.agentKinds), id: \.self) { sentence in
                    Text(verbatim: sentence).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            Text(verbatim: priority).font(.callout).foregroundStyle(.secondary).padding(.top, 4)
            let places = EngineSwitchModel.rows(value.order)
            ForEach(Array(places.enumerated()), id: \.element) { row, index in
                let choice = value.order[index]
                let name = engines.name(choice.agent)
                HStack(spacing: 8) {
                    Text(verbatim: "\(row + 1).").monospacedDigit().foregroundStyle(.secondary).frame(width: 20, alignment: .trailing)
                    Toggle(name, isOn: Binding(get: { value.order[index].used }, set: { value.order[index].used = $0 }))
                        .toggleStyle(.checkbox)
                    Spacer(minLength: 8)
                    Button { move(index, by: -1) } label: { Image(systemName: "chevron.up") }
                        .disabled(row == 0).accessibilityLabel("Move \(name) up").help("Move \(name) up")
                    Button { move(index, by: 1) } label: { Image(systemName: "chevron.down") }
                        .disabled(row == places.count - 1).accessibilityLabel("Move \(name) down").help("Move \(name) down")
                }
            }
            if let note = LimitChoice.openCodeNote(value) {
                Text(verbatim: note).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func move(_ index: Int, by offset: Int) {
        value.order = EngineSwitchModel.move(value.order, index, by: offset)
    }
}
