import Charts
import SwiftUI
import SwitchyardKit

/// One colour per model, the same in the chart, the table and the details. A model keeps the colour of its family when it can
/// (Opus orange, Sonnet blue, Haiku teal, GPT purple); a second model of one family, and any other model, takes a spare one.
struct ModelPalette {
    private static func rgb(_ r: Int, _ g: Int, _ b: Int) -> Color { Color(red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255) }
    private static let families: [(String, Color)] = [("opus", rgb(0xD9, 0x65, 0)), ("sonnet", rgb(0x2F, 0x7F, 0xE0)), ("haiku", rgb(0x1F, 0x9D, 0x8B)), ("gpt", rgb(0xA8, 0x69, 0xD6))]
    private static let spare: [Color] = [rgb(0xC2, 0x47, 0x7F), rgb(0x6B, 0x7A, 0x1F)]
    private let colors: [String: Color]

    init(_ report: ModelReport?) {
        var taken: [String: Color] = [:], used = Set<Int>(), spare = 0
        for m in report?.models ?? [] where m.name != ModelName.notAvailable {
            let lower = m.name.lowercased()
            if let i = Self.families.firstIndex(where: { lower.contains($0.0) }), !used.contains(i) { used.insert(i); taken[m.name] = Self.families[i].1 }
            else if spare < Self.spare.count { taken[m.name] = Self.spare[spare]; spare += 1 }
        }
        colors = taken
    }
    func color(_ name: String) -> Color { colors[name] ?? .gray }
}

func percentText(_ v: Double?) -> String { v.map { "\(Int(($0 * 100).rounded()))%" } ?? ModelName.notAvailable }

/// The cost of a model; "$12.00+" when part of it had no price.
func modelCostText(_ m: ModelUsage) -> String? { m.cost.map { formatCost($0) + (m.costIsLowerBound ? "+" : "") } }

struct ModelDot: View {
    let color: Color
    var body: some View { RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 9, height: 9).accessibilityHidden(true) }
}

/// Cost or tokens of one model per day, for a table row.
private struct ModelTrend: View {
    let model: ModelUsage, metric: UsageMetric, top: Double, color: Color
    var body: some View {
        Canvas { c, size in
            let v = model.days.map { metric == .cost ? $0.cost : Double($0.tokens) }
            guard v.count > 1, top > 0 else { return }
            var line = Path()
            for (i, x) in v.enumerated() {
                let p = CGPoint(x: size.width * CGFloat(i) / CGFloat(v.count - 1), y: size.height - 1 - CGFloat(min(1, x / top)) * (size.height - 2))
                if i == 0 { line.move(to: p) } else { line.addLine(to: p) }
            }
            c.stroke(line, with: .color(color), lineWidth: 1.5)
        }.frame(height: 18).accessibilityLabel("\(model.name) per day")
    }
}

/// Every model side by side: what it cost, and what its tokens were.
struct ModelTable: View {
    let report: ModelReport
    let palette: ModelPalette
    let metric: UsageMetric
    @Binding var selected: String?
    @State private var narrow = false

    var body: some View {
        let top = report.models.flatMap { $0.days }.map { metric == .cost ? $0.cost : Double($0.tokens) }.max() ?? 0
        Table(report.models, selection: $selected) {
            TableColumn("Model") { m in HStack(spacing: 6) { ModelDot(color: palette.color(m.name)); Text(m.name).lineLimit(1) } }.width(min: 90, ideal: 100)
            if !narrow { TableColumn("Per day") { ModelTrend(model: $0, metric: metric, top: top, color: palette.color($0.name)) }.width(min: 50, ideal: 56) }
            TableColumn("Cost") { m in unknown(modelCostText(m), "No price is known for this model") }.width(min: 50, ideal: 52)
            TableColumn("Share") { m in unknown(m.cost.map { percentText(report.totalCost > 0 ? $0 / report.totalCost : 0) }, "No price is known for this model") }.width(min: 36, ideal: 38)
            TableColumn("New input") { number(formatTokens($0.input)) }.width(min: 54, ideal: 58)
            TableColumn("From cache") { number(formatTokens($0.cacheRead)) }.width(min: 60, ideal: 66)
            TableColumn("To cache") { number($0.cacheWrite > 0 ? formatTokens($0.cacheWrite) : "–") }.width(min: 50, ideal: 54)
            TableColumn("Output") { number(formatTokens($0.output)) }.width(min: 44, ideal: 48)
            TableColumn("Agents") { number("\($0.agents.count)") }.width(min: 40, ideal: 44)
        }
        .scrollContentBackground(.hidden).frame(height: CGFloat(report.models.count) * 26 + 46)
        .onGeometryChange(for: Bool.self) { TableRoom.isNarrow($0.size.width) } action: { narrow = $0 }
        .accessibilityLabel("Models")
    }
    private func number(_ s: String) -> some View { Text(s).monospacedDigit().lineLimit(1) }
    /// A figure Core could not give is a dash that VoiceOver reads as "Not available", never a zero.
    @ViewBuilder private func unknown(_ s: String?, _ why: String) -> some View {
        if let s { number(s) } else { Text("–").foregroundStyle(.secondary).help(why).accessibilityLabel(ModelName.notAvailable) }
    }
}

/// The chosen model: its days, what its tokens were, and the agents that used it.
struct ModelDetail: View {
    let model: ModelUsage
    let report: ModelReport
    let palette: ModelPalette
    let metric: UsageMetric
    let days: Int
    @State private var hover: Date?

    private struct Part: Identifiable { let id: String; let tokens: UInt64; let strength: Double }
    private var parts: [Part] {
        [Part(id: "Read from cache", tokens: model.cacheRead, strength: 0.3), Part(id: "Written to cache", tokens: model.cacheWrite, strength: 0.55),
         Part(id: "New input", tokens: model.input, strength: 0.78), Part(id: "Output", tokens: model.output, strength: 1)].filter { $0.tokens > 0 }
    }
    private var color: Color { palette.color(model.name) }
    private func share(_ t: UInt64) -> Double { model.allTokens > 0 ? Double(t) / Double(model.allTokens) : 0 }
    private var toolText: String? { model.tool?.displayName ?? (model.usedByBothTools ? "Both tools" : nil) }

    var body: some View {
        Panel(title: model.name, trailing: { if let t = toolText { Text(t).font(.callout).foregroundStyle(.secondary) } }) {
            Text(summary).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.bottom, 10)
            chart
            Divider().padding(.vertical, 10)
            Text("What its tokens were").font(.callout.weight(.medium)).padding(.bottom, 6)
            GeometryReader { g in
                HStack(spacing: 2) {
                    ForEach(parts) { p in RoundedRectangle(cornerRadius: 2).fill(color.opacity(p.strength)).frame(width: max(3, (g.size.width - CGFloat(parts.count - 1) * 2) * share(p.tokens))) }
                }
            }.frame(height: 12).clipped().padding(.bottom, 4).accessibilityHidden(true)
            ForEach(parts) { p in
                HStack(spacing: 6) {
                    RoundedRectangle(cornerRadius: 2).fill(color.opacity(p.strength)).frame(width: 9, height: 9).accessibilityHidden(true)
                    Text(p.id); Spacer()
                    Text(formatTokens(p.tokens)).monospacedDigit()
                    Text(share(p.tokens) < 0.01 ? "<1%" : percentText(share(p.tokens))).foregroundStyle(.secondary).monospacedDigit().frame(minWidth: 40, alignment: .trailing)
                }.padding(.vertical, 3).accessibilityElement(children: .combine)
            }
            Divider().padding(.vertical, 6)
            FactRow(name: "Agents that used it", value: "\(model.agents.count)")
            FactRow(name: "Average cost per agent", value: model.costPerAgent.map(formatCost) ?? ModelName.notAvailable)
        }
        Panel("Agents that used \(model.name)") {
            let top = model.agents.map(value).max() ?? 0
            ForEach(model.agents.prefix(6)) { a in
                ShareRow(name: a.name, value: metric == .cost ? (a.cost.map(formatCost) ?? "–") : formatTokens(a.tokens), note: "", share: top > 0 ? value(a) / top : 0, color: color)
            }
            if model.agents.count > 6 { Text("and \(model.agents.count - 6) more").font(.caption).foregroundStyle(.secondary).padding(.top, 4) }
        }
    }

    private func value(_ a: ModelUsage.AgentShare) -> Double { metric == .cost ? a.cost ?? 0 : Double(a.tokens) }

    private var summary: String {
        let tokens = report.totalTokens > 0 ? Double(model.tokens) / Double(report.totalTokens) : 0
        guard let cost = model.cost else { return "\(percentText(tokens)) of the tokens. No price is known for it, so its cost is not counted." }
        var text = "\(percentText(report.totalCost > 0 ? cost / report.totalCost : 0)) of the cost with \(percentText(tokens)) of the tokens."
        if model.costIsLowerBound { text += " Part of it has no price, so the cost is at least this." }
        else if let c = UsageComparison.text(now: cost, before: model.previousCost) { text += " It cost \(c.replacingOccurrences(of: "before", with: "the \(days) days before"))." }
        return text
    }

    @ViewBuilder private var chart: some View {
        if metric == .cost && model.cost == nil {
            Text("No cost to show per day.").foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading)
        } else {
            let day = hover.flatMap { h in model.days.first { Calendar.current.isDate($0.date, inSameDayAs: h) } }
            let busiest = model.days.max { a, b in metric == .cost ? a.cost < b.cost : a.tokens < b.tokens }
            let shown = day ?? busiest
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(day == nil ? "Busiest day" : "").foregroundStyle(.secondary)
                    Text(shown?.date.formatted(.dateTime.day().month()) ?? "").foregroundStyle(.secondary)
                    Spacer()
                    Text(shown.map { metric == .cost ? formatCost($0.cost) : formatTokens($0.tokens) } ?? "").monospacedDigit()
                }.font(.callout)
                Chart(model.days) { d in
                    BarMark(x: .value("Day", d.date, unit: .day), y: .value("Value", metric == .cost ? d.cost : Double(d.tokens))).foregroundStyle(color)
                        .opacity(day == nil || day?.date == d.date ? 1 : 0.4)
                }
                .chartXSelection(value: $hover).chartYAxis(.hidden).chartXScale(range: .plotDimension(endPadding: 22))
                .chartXAxis { AxisMarks(values: .automatic(desiredCount: 3)) { _ in AxisValueLabel(format: .dateTime.day().month()) } }
                .frame(height: 90)
                .accessibilityElement().accessibilityLabel("\(model.name) \(metric == .cost ? "cost" : "tokens") per day")
                .accessibilityValue(shown.map { "Busiest day \($0.date.formatted(.dateTime.day().month())), \(metric == .cost ? formatCost($0.cost) : formatTokens($0.tokens))" } ?? "No data")
            }
        }
    }
}
