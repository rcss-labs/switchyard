import Charts
import SwiftUI
import SwitchyardKit

extension UsageRow {
    // Sortable values for the table headers.
    var resultText: String { state?.label ?? "Discarded" }
    var workedKey: Double { Double(workedSeconds ?? 0) }
    var waitedKey: Double { Double(waitedSeconds ?? 0) }
    var costKey: Double { cost ?? 0 }
}

nonisolated(unsafe) private let columnKeyPaths: [(PartialKeyPath<UsageRow>, UsageColumn)] = [
    (\UsageRow.name, .agent), (\UsageRow.toolName, .tool), (\UsageRow.repositoryLabel, .repository), (\UsageRow.modelLabel, .model),
    (\UsageRow.resultText, .result), (\UsageRow.workedKey, .worked), (\UsageRow.waitedKey, .waited), (\UsageRow.costKey, .cost),
]

struct UsageView: View {
    @Environment(AppStore.self) private var store
    @State private var selected: Date?

    var body: some View {
        let model = store.usage
        VStack(spacing: 0) {
            controls(model)
            Divider()
            if let report = model.report {
                if report.isEmpty { empty(report, model) } else { content(report, model) }
            } else {
                InsightMessage(phase: model.phase, unsupportedTitle: "Usage history is not available",
                               unsupportedMessage: "This version of Switchyard Core does not record usage history. Update Core to use this screen.",
                               retry: { Task { await model.load() } })
            }
        }
        .navigationTitle("Usage")
        .task(id: "\(model.days)-\(store.connection == .connected)") { if store.connection == .connected { await model.load() } }
    }

    private func controls(_ model: UsageModel) -> some View {
        @Bindable var model = model
        return HStack(spacing: 12) {
            Picker("Period", selection: $model.days) { Text("7 days").tag(7); Text("30 days").tag(30); Text("90 days").tag(90) }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
            Spacer()
            Picker("Show", selection: $model.metric) { Text("Cost").tag(UsageMetric.cost); Text("Tokens").tag(UsageMetric.tokens) }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
        }.controlSize(.small).padding(.horizontal, 12).padding(.vertical, 6)
    }

    private func empty(_ report: UsageReport, _ model: UsageModel) -> some View {
        EmptyState(title: "No usage in the last \(model.days) days", symbol: "chart.bar",
                   message: "Cost, tokens and the time agents worked appear here once an agent has worked. \(sinceNote(report))")
    }

    private func sinceNote(_ report: UsageReport) -> String {
        report.timesSince.map { "Worked and waited times count from \($0.formatted(date: .abbreviated, time: .shortened))." } ?? "Core has not recorded any state change yet, so worked and waited times are collecting data."
    }

    private func text(_ v: Double, _ metric: UsageMetric) -> String { metric == .cost ? formatCost(v) : formatTokens(UInt64(v.rounded())) }

    private func content(_ report: UsageReport, _ model: UsageModel) -> some View {
        let metric = model.metric
        return ScrollView {
            VStack(spacing: 20) {
                figures(report, model)
                SideBySide {
                    Panel(title: metric == .cost ? "Cost per day" : "Tokens per day", trailing: { legend(report, metric) }) { chart(report, metric) }
                    Panel("Agents") { table(report, model) }
                } right: {
                    Panel(title: "Who took the most", trailing: {
                        @Bindable var model = model
                        Picker("Group by", selection: $model.grouping) {
                            Text("Agent").tag(UsageGrouping.agent); Text("With").tag(UsageGrouping.tool)
                            Text("Repository").tag(UsageGrouping.repository); Text("Model").tag(UsageGrouping.model)
                        }.labelsHidden().fixedSize().controlSize(.small)
                    }) { groups(report, model) }
                    Panel("What was done") {
                        FactRow(name: "Agents finished", value: "\(report.finishedCount)")
                        FactRow(name: "Pull requests opened", value: "\(report.pullRequestCount)")
                        FactRow(name: "Approvals I answered", value: "\(report.approvalsAnswered)")
                        FactRow(name: "Denied", value: "\(report.approvalsDenied)")
                    }
                }
            }.padding(16)
        }
    }

    private func figures(_ report: UsageReport, _ model: UsageModel) -> some View {
        HStack(spacing: 12) {
            Figure(label: "Estimated cost", value: report.totalCost.map(formatCost) ?? ModelName.notAvailable,
                   note: report.totalCost == nil && report.costIsLowerBound ? "no price known for \(report.unpricedModels.joined(separator: ", "))"
                       : report.costIsLowerBound ? "last \(model.days) days, at least" : "last \(model.days) days")
                .help(report.costIsLowerBound ? "No price is known for \(report.unpricedModels.joined(separator: ", ")), so its cost counts as zero." : "")
            Figure(label: "Tokens", value: report.totalTokens.map(formatTokens) ?? ModelName.notAvailable, note: "in and out")
            Figure(label: "Agents worked", value: Figures.hours(report.workedSeconds), note: "\(report.sessionCount) agent\(report.sessionCount == 1 ? "" : "s")")
            Figure(label: "Waited for me", value: Figures.hours(report.waitedSeconds),
                   note: report.waitedSeconds == nil ? "Core records this from the first state change" : "approvals, plans, questions")
        }
    }

    private func legend(_ report: UsageReport, _ metric: UsageMetric) -> some View {
        let day = selected.flatMap { s in report.days.first { Calendar.current.isDate($0.date, inSameDayAs: s) } }
        return HStack(spacing: 12) {
            Text(day.map { $0.date.formatted(.dateTime.day().month()) } ?? "Total").foregroundStyle(.secondary)
            ForEach(AgentKind.allCases, id: \.self) { tool in
                let figure: UsageFigure? = day != nil ? day?.figure(metric, tool: tool) : report.total(metric, tool: tool).map { UsageFigure(value: $0) }
                HStack(spacing: 5) {
                    RoundedRectangle(cornerRadius: 2).fill(agentColor(tool)).frame(width: 9, height: 9)
                    Text("\(tool.label) \(figure.map { ($0.atLeast ? "at least " : "") + text($0.value, metric) } ?? ModelName.notAvailable)").monospacedDigit()
                }
            }
        }.font(.callout)
    }

    @ViewBuilder private func chart(_ report: UsageReport, _ metric: UsageMetric) -> some View {
        if report.hasEntries { plot(report, metric) } else {
            Text("No usage was recorded in this period.").foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 120)
        }
    }

    private func plot(_ report: UsageReport, _ metric: UsageMetric) -> some View {
        Chart {
            ForEach(report.days) { day in
                ForEach(AgentKind.allCases, id: \.self) { tool in
                    BarMark(x: .value("Day", day.date, unit: .day), y: .value(metric == .cost ? "Cost" : "Tokens", day.value(metric, tool: tool)))
                        .foregroundStyle(agentColor(tool))
                        .opacity(selected == nil || Calendar.current.isDate(day.date, inSameDayAs: selected!) ? 1 : 0.4)
                }
            }
        }
        .chartXSelection(value: $selected)
        .chartYAxis {
            AxisMarks(position: .leading) { v in
                AxisGridLine()
                AxisValueLabel { if let d = v.as(Double.self) { Text(metric == .cost ? "$\(Int(d))" : formatTokens(UInt64(max(0, d)))) } }
            }
        }
        .frame(minHeight: 260, idealHeight: 340).containerRelativeFrame(.vertical) { h, _ in max(260, h * 0.42) }
        .accessibilityElement()
        .accessibilityLabel(metric == .cost ? "Cost per day" : "Tokens per day")
        .accessibilityValue(chartDescription(report, metric))
    }

    private func chartDescription(_ report: UsageReport, _ metric: UsageMetric) -> String {
        func figure(_ v: Double?) -> String { v.map { text($0, metric) } ?? ModelName.notAvailable }
        var parts = ["\(report.days.count) days, \(figure(report.total(metric, tool: nil))) in total."]
        for tool in AgentKind.allCases { parts.append("\(tool.label) \(figure(report.total(metric, tool: tool))).") }
        if let top = report.days.max(by: { $0.value(metric, tool: nil) < $1.value(metric, tool: nil) }), top.value(metric, tool: nil) > 0 {
            parts.append("The busiest day was \(top.date.formatted(.dateTime.day().month(.wide))) with \(text(top.value(metric, tool: nil), metric)).")
        }
        return parts.joined(separator: " ")
    }

    private func groups(_ report: UsageReport, _ model: UsageModel) -> some View {
        let all = report.groups(by: model.grouping, metric: model.metric)
        let shown = Array(all.prefix(10))
        let top = shown.first?.value ?? 1
        return VStack(spacing: 0) {
            if shown.isEmpty { Text("No usage was recorded in this period.").foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading) }
            ForEach(shown) { g in
                ShareRow(name: g.name, value: text(g.value, model.metric), note: "\(Int((g.share * 100).rounded()))%", share: top > 0 ? g.value / top : 0,
                         color: g.tool.map(agentColor) ?? .secondary)
            }
            if all.count > shown.count {
                Text("and \(all.count - shown.count) more").font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.top, 4)
            }
        }
    }

    private func table(_ report: UsageReport, _ model: UsageModel) -> some View {
        let sorted = report.rows(sortedBy: model.sort)
        let order = Binding<[KeyPathComparator<UsageRow>]>(
            get: { [comparator(for: model.sort)] },
            set: { new in
                guard let first = new.first, let column = columnKeyPaths.first(where: { $0.0 == first.keyPath })?.1 else { return }
                model.sort = UsageSort(column: column, ascending: first.order == .forward)
            })
        return Table(sorted, sortOrder: order) {
            TableColumn("Agent", value: \.name).width(min: 120, ideal: 260)
            TableColumn("With", value: \.toolName).width(min: 70, ideal: 100)
            TableColumn("Repository", value: \.repositoryLabel).width(min: 60, ideal: 90)
            TableColumn("Model", value: \.modelLabel).width(min: 70, ideal: 110)
            TableColumn("Result", value: \.resultText).width(min: 70, ideal: 110)
            TableColumn("Worked", value: \.workedKey) { Text(Figures.hours($0.workedSeconds, decimals: true)).monospacedDigit() }.width(min: 52, ideal: 70)
            TableColumn("Waited for me", value: \.waitedKey) { r in
                Text(Figures.hours(r.waitedSeconds, decimals: true)).monospacedDigit()
                    .foregroundStyle((r.waitedSeconds ?? 0) > 8 * 3600 ? Brand.orangeText : .primary)
            }.width(min: 68, ideal: 95)
            TableColumn("Cost", value: \.costKey) { r in
                Text(r.cost.map(formatCost) ?? ModelName.notAvailable).monospacedDigit().foregroundStyle(r.cost == nil ? .secondary : .primary)
            }.width(min: 56, ideal: 80)
        }
        .scrollContentBackground(.hidden).frame(height: CGFloat(min(sorted.count, 12)) * 24 + 46)
    }

    private func comparator(for sort: UsageSort) -> KeyPathComparator<UsageRow> {
        let order: SortOrder = sort.ascending ? .forward : .reverse
        switch sort.column {
        case .agent: return KeyPathComparator(\.name, order: order)
        case .tool: return KeyPathComparator(\.toolName, order: order)
        case .repository: return KeyPathComparator(\.repositoryLabel, order: order)
        case .model: return KeyPathComparator(\.modelLabel, order: order)
        case .result: return KeyPathComparator(\.resultText, order: order)
        case .worked: return KeyPathComparator(\.workedKey, order: order)
        case .waited: return KeyPathComparator(\.waitedKey, order: order)
        case .cost, .tokens: return KeyPathComparator(\.costKey, order: order)
        }
    }
}
