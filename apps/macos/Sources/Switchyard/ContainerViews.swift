import SwiftUI
import SwitchyardKit

extension ContainerHealth {
    var label: String { switch self { case .healthy: return "Healthy"; case .starting: return "Starting"; case .unhealthy: return "Unhealthy"; case .none: return "Running" } }
    var color: Color { switch self { case .healthy: return .green; case .starting: return .blue; case .unhealthy: return .red; case .none: return .secondary } }
    var symbol: String { switch self { case .healthy: return "checkmark.circle.fill"; case .starting: return "clock.fill"; case .unhealthy: return "exclamationmark.triangle.fill"; case .none: return "circle.fill" } }
}

struct HealthLabel: View {
    let health: ContainerHealth
    var body: some View {
        HStack(spacing: 5) { Image(systemName: health.symbol).foregroundStyle(health.color).imageScale(.small).accessibilityHidden(true); Text(health.label).lineLimit(1) }
            .accessibilityElement(children: .combine)
    }
}

/// The running containers, under the agent each belongs to. Everything in them is text from Docker: shown as plain text.
struct ContainersPanel: View {
    let containers: [MachineContainer]
    let knownAgents: Set<String>
    let agentName: (String) -> String
    let selected: String?
    let select: (String) -> Void
    let historyTitle: String
    @State private var filter = ContainerFilter.all
    @State private var narrow = false

    private var groups: [ContainerGroup] { ContainerGroup.make(containers, filter: filter, knownAgents: knownAgents) }

    var body: some View {
        let groups = groups
        let shown = groups.flatMap(\.items)
        Panel(title: "Containers", trailing: {
            Text(ContainerGroup.summary(shown)).font(.callout).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
            Picker("Show", selection: $filter) { ForEach(ContainerFilter.allCases, id: \.self) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented).labelsHidden().fixedSize().controlSize(.small)
        }) {
            let top = max(5, containers.flatMap(\.cpuHistory).compactMap { $0 }.max() ?? 5)
            Table(of: MachineContainer.self, selection: Binding(get: { selected }, set: { if let id = $0 { select(id) } })) {
                TableColumn("Container") { Text($0.title).lineLimit(1).help($0.title) }.width(min: 110, ideal: 120)
                TableColumn("State") { HealthLabel(health: $0.health) }.width(min: 78, ideal: 90)
                if !narrow { TableColumn("Image") { Text($0.image).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help($0.image) }.width(min: 60, ideal: 84) }
                TableColumn(historyTitle) { MiniGraph(values: $0.cpuHistory, top: top) }.width(min: 60, ideal: 64)
                TableColumn("Now") { number($0.load.cpuPercent.map(Figures.percent)) }.width(min: 32, ideal: 34)
                TableColumn("Memory") { number($0.load.memoryBytes.map { Figures.binary(Double($0)) }) }.width(min: 52, ideal: 58)
                TableColumn("Ports") { number(ContainerText.publishedPorts($0)) }.width(min: 40, ideal: 44)
                TableColumn("Up for") { number(ContainerText.upFor($0.startedAt)) }.width(min: 42, ideal: 44)
            } rows: {
                ForEach(groups) { g in
                    Section { ForEach(g.items) { TableRow($0) } } header: {
                        HStack(spacing: 6) {
                            Image(systemName: g.agentId == nil ? "shippingbox" : "terminal").foregroundStyle(g.agentId == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(Brand.orangeText)).accessibilityHidden(true)
                            Text(g.agentId.map(agentName) ?? ContainerGroup.noAgentTitle).foregroundStyle(.primary)
                            Text(ContainerGroup.summary(g.items)).fontWeight(.regular).foregroundStyle(.secondary).monospacedDigit()
                        }
                    }
                }
            }
            .scrollContentBackground(.hidden).frame(height: CGFloat(shown.count) * 26 + CGFloat(groups.count) * 46 + 32)
            .onGeometryChange(for: Bool.self) { TableRoom.isNarrow($0.size.width) } action: { narrow = $0 }
            .accessibilityLabel("Containers")
            if shown.isEmpty { Text("No containers match.").foregroundStyle(.secondary).padding(.top, 4) }
        }
    }
    private func number(_ s: String?) -> some View { Text(s ?? "–").monospacedDigit().lineLimit(1) }
}

/// The chosen container, and why Switchyard says it belongs to that agent.
struct ContainerDetail: View {
    @Environment(AppStore.self) private var store
    let container: MachineContainer
    let knownAgents: Set<String>
    let agentName: (String) -> String
    let showAgent: (String) -> Void

    private var why: String {
        guard let id = container.agentId(knownAgents: knownAgents) else { return "No agent's folder or repository is behind it." }
        switch container.relation {
        case .ownFolder: return "Started from this agent's own folder."
        case .repository:
            let repo = store.session(id)?.repoPath.map { ($0 as NSString).lastPathComponent }
            return "Started from the \(repo ?? "agent's") repository, where this agent works, but not from its own folder. You may have started it yourself."
        case .none: return "No agent's folder or repository is behind it."
        }
    }

    var body: some View {
        Panel(title: container.title, trailing: { HealthLabel(health: container.health).font(.callout) }) {
            if let id = container.agentId(knownAgents: knownAgents) {
                HStack {
                    Image(systemName: "terminal").foregroundStyle(Brand.orangeText).accessibilityHidden(true)
                    Text(agentName(id)).fontWeight(.medium).lineLimit(2)
                    Spacer()
                    Button("Show Agent") { showAgent(id) }.controlSize(.small)
                }.padding(.bottom, 4)
            }
            Text(why).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.bottom, 8)
            Divider().padding(.bottom, 4)
            FactRow(name: "Processor", value: container.load.cpuPercent.map(Figures.percent) ?? Figures.notAvailable)
            FactRow(name: "Memory", value: ContainerText.memoryText(container))
            FactRow(name: "Disk", value: container.load.diskBytesPerSecond.map(Figures.rate) ?? Figures.notAvailable)
            FactRow(name: "Network", value: container.load.networkBytesPerSecond.map(Figures.rate) ?? Figures.notAvailable)
            FactRow(name: "Up for", value: ContainerText.upFor(container.startedAt))
            if container.restarts > 0 { FactRow(name: "Restarted", value: "\(container.restarts) time\(container.restarts == 1 ? "" : "s")") }
            Divider().padding(.vertical, 6)
            detail("Image", [container.image])
            if let p = container.project { detail("Compose project", [p + (container.service.map { ", service \($0)" } ?? "")]) }
            if !container.ports.isEmpty { detail("Ports", container.ports) }
            if let f = container.folder { detail("Started from", [f]) }
            if !container.mounts.isEmpty { detail("Folders it uses", container.mounts) }
            if !container.volumes.isEmpty { detail("Volumes", container.volumes) }
            detail("ID", [container.id])
        }
    }

    @ViewBuilder private func detail(_ name: String, _ values: [String]) -> some View {
        if values.contains(where: { !$0.isEmpty }) {
            VStack(alignment: .leading, spacing: 1) {
                Text(name).font(.caption).foregroundStyle(.secondary)
                ForEach(Array(values.enumerated()), id: \.offset) { _, v in Text(v).font(.callout).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
            }.padding(.vertical, 4).frame(maxWidth: .infinity, alignment: .leading).accessibilityElement(children: .combine)
        }
    }
}

/// Docker as a whole: what runs and what it holds on disk, or the one line that says why there is nothing to show.
/// Not installed, or not reported (an older Core): nothing at all.
struct DockerPanel: View {
    let docker: DockerStatus
    let knownAgents: Set<String>
    var body: some View {
        switch docker.state {
        case .notInstalled: EmptyView()
        case .notRunning: Panel("Docker") { line("Docker is not running.") }
        case .noAccess: Panel("Docker") { line("This account may not use Docker.") }
        case .running:
            Panel(title: "Docker", trailing: { if let e = docker.engineText { Text(e).font(.callout).foregroundStyle(.secondary).lineLimit(1) } }) {
                let cpu = docker.containers.compactMap(\.load.cpuPercent), memory = docker.containers.compactMap(\.load.memoryBytes)
                FactRow(name: "Running", value: "\(docker.containers.count) (\(docker.containers.filter { $0.agentId(knownAgents: knownAgents) != nil }.count) from agents)")
                // Nothing runs: no processor or memory to add up, and zero would claim a measurement.
                if !docker.containers.isEmpty {
                    FactRow(name: "Processor", value: cpu.isEmpty ? Figures.notAvailable : Figures.percent(cpu.reduce(0, +)))
                    FactRow(name: "Memory", value: memory.isEmpty ? Figures.notAvailable : Figures.binary(Double(memory.reduce(0, +))))
                }
                FactRow(name: "Images on disk", value: docker.imagesBytes.map(Figures.size) ?? Figures.notAvailable)
                FactRow(name: "Volumes on disk", value: docker.volumesBytes.map(Figures.size) ?? Figures.notAvailable)
            }
        }
    }
    private func line(_ text: String) -> some View { Text(text).foregroundStyle(.secondary).padding(.vertical, 4).frame(maxWidth: .infinity, alignment: .leading) }
}
