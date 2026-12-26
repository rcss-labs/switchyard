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
    /// The tables have too little room for every column: the least needed one is left out (see `TableRoom`).
    @State private var narrowAgents = false

    var body: some View {
        let model = store.usage
        VStack(spacing: 0) {
            controls(model)
            Divider()
            if let report = model.report {
                if report.isEmpty { VStack { limitsPanel.padding([.horizontal, .top], 20); empty(report, model) } } else { content(report, model) }
            } else {
                InsightMessage(phase: model.phase, unsupportedTitle: "Usage history is not available",
                               unsupportedMessage: "This version of Switchyard Core does not record usage history. Update Core to use this screen.",
                               retry: { Task { await model.load() } })
            }
        }
        .navigationTitle("Usage")
        .task(id: "\(model.days)-\(store.connection == .connected)") { if store.connection == .connected { await model.load() } }
    }

    @ViewBuilder private var limitsPanel: some View {
        if store.limits.supported, store.limits.limits != nil { Panel("Limits") { LimitsCard().frame(maxWidth: 520, alignment: .leading).frame(maxWidth: .infinity, alignment: .leading) } }
    }

    private func controls(_ model: UsageModel) -> some View {
        @Bindable var model = model
        return HStack(spacing: 12) {
            Picker("Period", selection: $model.days) { Text("7 days").tag(7); Text("30 days").tag(30); Text("90 days").tag(90) }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
            Spacer()
            Picker("Colour by", selection: $model.splitByModel) { Text("By model").tag(true); Text("By tool").tag(false) }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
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
        let palette = ModelPalette(model.models)
        return ScrollView {
            VStack(spacing: 20) {
                limitsPanel
                figures(report, model)
                SideBySide(rightWidth: 320, threshold: 1040) {
                    Panel(title: metric == .cost ? "Cost per day" : "Tokens per day", trailing: { if model.splitByModel, let models = model.models { modelLegend(models, palette, metric) } else { legend(report, metric) } }) {
                        if model.splitByModel, let models = model.models { modelPlot(models, palette, metric) } else { chart(report, metric) }
                    }
                    if let models = model.models {
                        Panel("Models") {
                            ModelTable(report: models, palette: palette, metric: metric, selected: Binding(get: { chosen(models, model)?.name }, set: { if let n = $0 { model.selectedModel = n } }))
                        }
                    }
                    Panel("Agents") { table(report, model) }
                } right: {
                    if let models = model.models, let one = chosen(models, model) { ModelDetail(model: one, report: models, palette: palette, metric: metric, days: model.days) }
                    Panel(title: "Who took the most", trailing: {
                        @Bindable var model = model
                        Picker("Group by", selection: $model.grouping) {
                            Text("Agent").tag(UsageGrouping.agent); Text("With").tag(UsageGrouping.tool)
                            Text("Repository").tag(UsageGrouping.repository); Text("Model").tag(UsageGrouping.model)
                        }.labelsHidden().fixedSize().controlSize(.small)
                    }) { groups(report, model, palette) }
                    Panel("What was done") {
                        FactRow(name: "Agents finished", value: "\(report.finishedCount)")
                        FactRow(name: "Pull requests opened", value: "\(report.pullRequestCount)")
                        if let cost = report.totalCost {
                            // Part of the cost has no price: every figure made from it is at least that much.
                            let atLeast = report.costIsLowerBound ? "at least " : ""
                            Divider().padding(.vertical, 6)
                            FactRow(name: "Average per day", value: atLeast + formatCost(cost / Double(max(1, model.days))))
                            if report.pullRequestCount > 0 { FactRow(name: "Cost per pull request", value: atLeast + formatCost(cost / Double(report.pullRequestCount))) }
                            if let s = report.workedSeconds, s > 0 { FactRow(name: "Cost per hour worked", value: atLeast + formatCost(cost / (Double(s) / 3600))) }
                            if let day = report.days.max(by: { $0.value(.cost, tool: nil) < $1.value(.cost, tool: nil) }) {
                                FactRow(name: "Most expensive day", value: "\(day.date.formatted(.dateTime.day().month())), \(formatCost(day.value(.cost, tool: nil)))")
                            }
                        }
                    }
                }
            }.padding(16)
        }
    }

    private func figures(_ report: UsageReport, _ model: UsageModel) -> some View {
        HStack(spacing: 12) {
            Figure(label: "Estimated cost", value: report.totalCost.map(formatCost) ?? ModelName.notAvailable,
                   note: report.totalCost == nil && report.costIsLowerBound ? "no price known for \(report.unpricedModels.joined(separator: ", "))"
                       : report.costIsLowerBound ? "last \(model.days) days, at least"
                       : UsageComparison.text(now: report.totalCost, before: model.models?.previousCost) ?? "last \(model.days) days")
                .help(report.costIsLowerBound ? "No price is known for \(report.unpricedModels.joined(separator: ", ")), so its cost counts as zero." : "")
            Figure(label: "Tokens", value: report.totalTokens.map(formatTokens) ?? ModelName.notAvailable, note: "in and out")
            Figure(label: "Read from cache", value: percentText(model.models?.cacheShare), note: "of what the models read")
            Figure(label: "Agents worked", value: Figures.hours(report.workedSeconds), note: "\(report.sessionCount) agent\(report.sessionCount == 1 ? "" : "s")")
            Figure(label: "Waited for me", value: Figures.hours(report.waitedSeconds),
                   note: report.waitedSeconds == nil ? "Core records this from the first state change" : "questions from agents")
        }
    }

    private func chosen(_ models: ModelReport, _ model: UsageModel) -> ModelUsage? { models.model(model.selectedModel) ?? models.models.first }

    /// What a model did in the period, or on the chosen day; "–" for a cost nobody could price, never "$0".
    private func modelFigure(_ m: ModelUsage, day: Date?, _ metric: UsageMetric) -> String {
        if let day {
            let d = m.days.first { Calendar.current.isDate($0.date, inSameDayAs: day) }
            return metric == .cost ? (m.cost == nil ? "–" : formatCost(d?.cost ?? 0)) : formatTokens(d?.tokens ?? 0)
        }
        return metric == .cost ? modelCostText(m) ?? "–" : formatTokens(m.tokens)
    }

    private func modelLegend(_ models: ModelReport, _ palette: ModelPalette, _ metric: UsageMetric) -> some View {
        HStack(spacing: 12) {
            let day = selected
            Text(day.map { $0.formatted(.dateTime.day().month()) } ?? "Total").foregroundStyle(.secondary)
            ForEach(models.models) { m in
                HStack(spacing: 5) { ModelDot(color: palette.color(m.name)); Text("\(m.name) \(modelFigure(m, day: day, metric))").monospacedDigit().lineLimit(1) }
                    .accessibilityElement(children: .combine)
            }
        }.font(.callout)
    }

    private func modelPlot(_ models: ModelReport, _ palette: ModelPalette, _ metric: UsageMetric) -> some View {
        Chart {
            ForEach(models.models) { m in
                ForEach(m.days) { day in
                    BarMark(x: .value("Day", day.date, unit: .day), y: .value(metric == .cost ? "Cost" : "Tokens", metric == .cost ? day.cost : Double(day.tokens)))
                        .foregroundStyle(palette.color(m.name))
                        .opacity(selected == nil || Calendar.current.isDate(day.date, inSameDayAs: selected!) ? 1 : 0.4)
                }
            }
        }
        .chartXSelection(value: $selected)
        .chartYAxis {
            AxisMarks(position: .leading) { v in
                AxisGridLine()
                AxisValueLabel { if let d = v.as(Double.self) { Text(metric == .cost ? (d >= 10 ? "$\(Int(d))" : formatCost(d)) : formatTokens(UInt64(max(0, d)))) } }
            }
        }
        .frame(minHeight: 220, idealHeight: 300).containerRelativeFrame(.vertical) { h, _ in max(220, h * 0.34) }
        .accessibilityElement().accessibilityLabel(metric == .cost ? "Cost per day by model" : "Tokens per day by model")
        .accessibilityValue(models.models.map { "\($0.name) \(modelFigure($0, day: nil, metric))" }.joined(separator: ", "))
    }

    private func legend(_ report: UsageReport, _ metric: UsageMetric) -> some View {
        let day = selected.flatMap { s in report.days.first { Calendar.current.isDate($0.date, inSameDayAs: s) } }
        return VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 12) {
                Text(day.map { $0.date.formatted(.dateTime.day().month()) } ?? "Total").foregroundStyle(.secondary)
                ForEach(report.buckets, id: \.self) { bucket in
                    let figure: UsageFigure? = day != nil ? day?.figure(metric, bucket: bucket) : report.totalFigure(metric, bucket: bucket)
                    HStack(spacing: 5) {
                        RoundedRectangle(cornerRadius: 2).fill(bucketColor(bucket)).frame(width: 9, height: 9)
                        Text("\(bucket.label) \(figure.map { ($0.atLeast ? "at least " : "") + text($0.value, metric) } ?? ModelName.notAvailable)").monospacedDigit()
                    }
                }
            }
            if let note = report.openCodeNote { Text(note).font(.caption).foregroundStyle(.secondary) }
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
                ForEach(report.buckets, id: \.self) { bucket in
                    BarMark(x: .value("Day", day.date, unit: .day), y: .value(metric == .cost ? "Cost" : "Tokens", day.value(metric, bucket: bucket)))
                        .foregroundStyle(bucketColor(bucket))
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
        for bucket in report.buckets { parts.append("\(bucket.label) \(figure(report.total(metric, tool: bucket.tool))).") }
        if let top = report.days.max(by: { $0.value(metric, tool: nil) < $1.value(metric, tool: nil) }), top.value(metric, tool: nil) > 0 {
            parts.append("The busiest day was \(top.date.formatted(.dateTime.day().month(.wide))) with \(text(top.value(metric, tool: nil), metric)).")
        }
        return parts.joined(separator: " ")
    }

    private func groups(_ report: UsageReport, _ model: UsageModel, _ palette: ModelPalette) -> some View {
        let all = report.groups(by: model.grouping, metric: model.metric)
        let shown = Array(all.prefix(10))
        let top = shown.first?.value ?? 1
        return VStack(spacing: 0) {
            if shown.isEmpty { Text("No usage was recorded in this period.").foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading) }
            ForEach(shown) { g in
                ShareRow(name: g.name, value: text(g.value, model.metric), note: "\(Int((g.share * 100).rounded()))%", share: top > 0 ? g.value / top : 0,
                         color: model.grouping == .model ? palette.color(g.name) : g.tool.map(agentColor) ?? .secondary)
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
            TableColumn("Agent", value: \.name).width(min: 90, ideal: narrowAgents ? 120 : 110)
            TableColumn("With", value: \.toolName).width(min: 60, ideal: 80)
            if !narrowAgents { TableColumn("Repository", value: \.repositoryLabel).width(min: 56, ideal: 62) }
            TableColumn("Model", value: \.modelLabel).width(min: 70, ideal: 78)
            TableColumn("Result", value: \.resultText).width(min: 60, ideal: 88)
            TableColumn("Worked", value: \.workedKey) { Text(Figures.hours($0.workedSeconds, decimals: true)).monospacedDigit() }.width(min: 46, ideal: 46)
            TableColumn("Waited", value: \.waitedKey) { r in
                Text(Figures.hours(r.waitedSeconds, decimals: true)).monospacedDigit()
                    .foregroundStyle((r.waitedSeconds ?? 0) > 8 * 3600 ? Brand.orangeText : .primary)
            }.width(min: 46, ideal: 46)
            TableColumn("Cost", value: \.costKey) { r in
                Text(r.cost.map(formatCost) ?? ModelName.notAvailable).monospacedDigit().foregroundStyle(r.cost == nil ? .secondary : .primary)
            }.width(min: 48, ideal: 50)
        }
        .scrollContentBackground(.hidden).frame(height: CGFloat(min(sorted.count, 12)) * 24 + 46)
        .onGeometryChange(for: Bool.self) { TableRoom.isNarrow($0.size.width) } action: { narrowAgents = $0 }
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
