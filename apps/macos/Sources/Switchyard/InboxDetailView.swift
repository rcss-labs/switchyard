import SwiftUI
import SwitchyardKit

/// Source, type, number and the link to the original. Never taller than one line, even in the narrowest column.
struct InboxDetailHeader: View {
    let item: SourceItem
    let jiraBaseUrl: String
    var yumdrakeUrl = ""
    var reading = false

    var body: some View {
        HStack(spacing: 7) {
            Image(systemName: item.source.symbol)
            Text([item.source.label, item.detail?.typeLabel ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")).lineLimit(1)
            if let number = item.number {
                Text(number).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle).help(number)
            }
            if reading {
                ProgressView().controlSize(.small).scaleEffect(0.7).frame(width: 14, height: 14)
                    .help("Reading it from \(item.source.label)…").accessibilityLabel("Reading it from \(item.source.label)")
            }
            Spacer(minLength: 8)
            if let link = ExternalLinks.link(for: item, jiraBaseUrl: jiraBaseUrl, yumdrakeUrl: yumdrakeUrl) {
                Link(destination: link.url) { Label(link.label, systemImage: "arrow.up.right.square") }.lineLimit(1).fixedSize()
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
    }
}

extension SourceItem {
    /// For a list row, where the owner of a repository is the part to leave out.
    var shortNumber: String? { number.map { source == .github ? String($0.split(separator: "/").last ?? "") : $0 } }

    /// The chips of the item; its status alone while Core has not laid it out.
    var chips: [ItemChip] {
        if let detail, !detail.chips.isEmpty { return detail.chips }
        return source == .slack || source == .aws || status.isEmpty ? [] : [ItemChip(status)]
    }
}

struct InboxDetail: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let send: () -> Void

    /// Text is easier to read when its lines do not run across a whole wide window.
    private static let textWidth: CGFloat = 760

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                InboxDetailHeader(item: item, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl, reading: store.openingItems.contains(item.id))
                Text(item.title).font(.system(size: 22, weight: .semibold)).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .followingDirection(of: item.title)
                    .accessibilityAddTraits(.isHeader)
                if let subtitle = item.detail?.subtitle { Text(subtitle).foregroundStyle(.secondary).textSelection(.enabled) }
                if !item.chips.isEmpty {
                    WrapLayout { ForEach(Array(item.chips.enumerated()), id: \.offset) { ToneChip(chip: $0.element) } }
                }
                if let facts = item.detail?.facts, !facts.isEmpty { InboxFacts(facts: facts) }
                if let changes = store.openedChanges[item.id] ?? (item.changes.isEmpty ? nil : item.changes) { InboxChanges(changes: changes) }
                if store.isHeld(item.id) {
                    Label("This item left the list. It stays here while something is typed for it.", systemImage: "tray.and.arrow.up")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                InboxActionBar(item: item, send: send).id(item.id).padding(.top, 2)
                InboxWriting(item: item).id(item.id)
                TicketCheckCard(item: item, start: send).id(item.id)
                Divider()
                if let problem = store.openErrors[item.id] { problemLine(problem) }
                if let digest = item.detail?.digest, digest.state != .ready { InboxDigestBanner(digest: digest) { Task { await store.retrySummary(item.id) } } }
                content
            }
            .padding(.horizontal, 24).padding(.vertical, 18)
            .frame(maxWidth: Self.textWidth + 48, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color(nsColor: .textBackgroundColor))
        // Asked when the item is opened, and again when it changed at its source; Core keeps the answer.
        .task(id: "\(item.id) \(item.updatedAt.timeIntervalSince1970) \(store.ticketChecks.generation) \(store.ticketChecks.isShown(for: item))") {
            await store.ticketChecks.load(item.id)
        }
    }

    @ViewBuilder private var content: some View {
        if let sections = item.detail?.sections, !sections.isEmpty {
            VStack(alignment: .leading, spacing: 24) {
                ForEach(Array(sections.enumerated()), id: \.offset) { _, section in
                    InboxSection(item: item, section: section)
                        // A section that Core now sends closed (or open) starts that way.
                        .id("\(section.title) \(section.collapsed)")
                }
            }
            .padding(.top, 4)
        } else if item.body.isEmpty {
            Text("No description.").foregroundStyle(.secondary)
        } else {
            MarkdownView(text: item.body)
        }
    }

    private func problemLine(_ problem: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.circle")
            Text(problem).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            Button("Try again") { Task { await store.openItem(item.id) } }.buttonStyle(.link)
                .disabled(store.openingItems.contains(item.id))
        }
        .font(.callout)
        .foregroundStyle(.secondary)
    }
}

private struct InboxFacts: View {
    let facts: [ItemFact]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(ItemFact.lines(facts).enumerated()), id: \.offset) { _, line in
                // One alone takes the width it needs: a column of the grid would break a time in two.
                if line.count == 1, let fact = line.first {
                    cell(fact).frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 116), spacing: 14, alignment: .topLeading)], alignment: .leading, spacing: 12) {
                        ForEach(Array(line.enumerated()), id: \.offset) { _, fact in cell(fact) }
                    }
                }
            }
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.035)))
    }

    private func cell(_ fact: ItemFact) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(fact.label).font(.system(size: 11)).foregroundStyle(.secondary)
            Text(fact.text).font(.callout.weight(.medium)).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .followingDirection(of: fact.text)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct InboxChanges: View {
    let changes: [String]
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("Changed since you last looked").font(.caption.weight(.semibold)).foregroundStyle(ItemTone.attention.ink)
            ForEach(changes, id: \.self) { Text("• \($0)").font(.callout) }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(ItemTone.attention.fill))
    }
}

/// A summary that is still being written, or could not be.
private struct InboxDigestBanner: View {
    let digest: Digest
    let retry: () -> Void

    var body: some View {
        let failed = digest.state == .failed
        HStack(alignment: .top, spacing: 10) {
            if failed { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(ItemTone.bad.ink) }
            else { ProgressView().controlSize(.small) }
            VStack(alignment: .leading, spacing: 3) {
                Text(failed ? "The summary did not work" : "Summarizing…").fontWeight(.semibold)
                Text(failed ? digest.problem ?? "The conversation is below." : "The conversation is below; the summary follows.")
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            Spacer(minLength: 8)
            if failed { Button("Try again", action: retry) }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 10).fill(failed ? ItemTone.bad.fill : ItemTone.info.fill))
    }
}

private struct InboxSection: View {
    let item: SourceItem
    let section: ItemSection
    @State private var open: Bool

    init(item: SourceItem, section: ItemSection) {
        self.item = item
        self.section = section
        _open = State(initialValue: !section.collapsed)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button { open.toggle() } label: {
                HStack(spacing: 7) {
                    Image(systemName: "chevron.right").font(.system(size: 10, weight: .bold)).foregroundStyle(.secondary)
                        .rotationEffect(.degrees(open ? 90 : 0)).frame(width: 10)
                    Text(section.title).font(.system(size: 15, weight: .semibold))
                    if let count = section.count {
                        Text(count).font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                            .padding(.horizontal, 7).padding(.vertical, 1.5)
                            .background(Capsule().fill(Color.primary.opacity(0.07)))
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isHeader)
            .accessibilityValue(open ? "Open" : "Closed")
            if open {
                if let markdown = section.markdown { MarkdownView(text: markdown) }
                if !section.links.isEmpty { InboxLinks(item: item, links: section.links) }
                if !section.comments.isEmpty { InboxComments(comments: section.comments) }
                if let note = section.note { Text(note).font(.caption).foregroundStyle(.secondary) }
            }
        }
    }
}

/// Subtasks, linked issues, checks and attachments: one row each, in columns.
private struct InboxLinks: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let links: [ItemLink]
    private var source: SourceKind { item.source }

    var body: some View {
        let keyed = links.contains { $0.key != nil }
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 8) {
            ForEach(Array(links.enumerated()), id: \.offset) { index, link in
                if index > 0 { Divider() }
                GridRow {
                    if keyed {
                        Text(link.key ?? "").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
                    }
                    HStack(spacing: 8) {
                        title(link).frame(maxWidth: .infinity, alignment: .leading)
                        GiveBundleButton(item: item, link: link)
                    }
                    if let chip = link.chip { ToneChip(chip: chip).gridColumnAlignment(.trailing) } else { Color.clear.frame(width: 0, height: 0) }
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.primary.opacity(0.12)))
    }

    @ViewBuilder private func title(_ link: ItemLink) -> some View {
        if let url = link.url.flatMap({ ExternalLinks.safeURL($0, source: source, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl) }) {
            Link(destination: url) { Text(link.title).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true) }
        } else {
            Text(link.title).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct InboxComments: View {
    let comments: [ItemComment]
    var body: some View {
        // Long threads are laid out as they are scrolled to. Short ones at once, so that nothing moves.
        if comments.reduce(0, { $0 + $1.markdown.utf8.count }) > 20_000 {
            LazyVStack(alignment: .leading, spacing: 0) { rows }
        } else {
            VStack(alignment: .leading, spacing: 0) { rows }
        }
    }

    private var rows: some View {
        ForEach(Array(comments.enumerated()), id: \.offset) { index, comment in
            if index > 0 { Divider() }
            InboxComment(comment: comment)
        }
    }
}

private struct InboxComment: View {
    let comment: ItemComment

    private var initials: String {
        comment.author.split(whereSeparator: { " -_.".contains($0) }).prefix(2).compactMap(\.first).map { String($0).uppercased() }.joined()
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Text(initials).font(.system(size: 10, weight: .bold)).foregroundStyle(.secondary)
                .frame(width: 26, height: 26).background(Circle().fill(Color.primary.opacity(0.08)))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 5) {
                WrapLayout(spacing: 8) {
                    Text(comment.author).fontWeight(.semibold)
                    if let at = comment.at {
                        Text(at.relative).font(.caption).foregroundStyle(.secondary).help(at.formatted(date: .abbreviated, time: .shortened)).padding(.top, 1.5)
                    }
                    if let chip = comment.chip { ToneChip(chip: chip) }
                    if comment.marked {
                        Label("You marked this", systemImage: "face.smiling").font(.caption.weight(.semibold)).foregroundStyle(ItemTone.attention.ink).padding(.top, 1.5)
                    }
                }
                if let place = comment.place {
                    Label(place, systemImage: "text.alignleft").font(.system(size: 11, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
                }
                // A review can be a decision with no words.
                if !comment.markdown.isEmpty { MarkdownView(text: comment.markdown) }
            }
        }
        .padding(.vertical, 11)
        .padding(.horizontal, comment.marked ? 12 : 0)
        .background(comment.marked ? ItemTone.attention.fill.opacity(0.55) : Color.clear)
        .overlay(alignment: .leading) { if comment.marked { Rectangle().fill(Brand.signalOrange).frame(width: 3) } }
    }
}
