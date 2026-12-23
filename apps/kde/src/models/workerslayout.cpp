#include "models/workerslayout.h"

#include <QHash>
#include <QSet>
#include <algorithm>
#include <cmath>

#include "client/wire.h"
#include "models/insight.h"

namespace sy {

namespace {

constexpr qreal boxWidth = 208, boxHeight = 66, gap = 16, rowGap = 32, rail = 16, margin = 20;
constexpr int columns = 3;
/// With more workers than this under the main agent, finished ones fold away: six rows of three are still read at once.
constexpr int foldAbove = 18;
/// They fold this many at a time, so the picture moves once for them and not for each.
constexpr int foldStep = 6;
constexpr qreal largest = 2, smallest = 0.3, readable = 0.7;

using Children = QHash<QString, QList<QString>>;

/// The parent of every worker but the main one. An unknown parent, or a loop of parents, is the main agent.
QHash<QString, QString> parentsOf(const QList<const Worker *> &all, const QString &main)
{
    QSet<QString> ids;
    for (const auto *w : all) ids.insert(w->id);
    QHash<QString, QString> parents;
    for (const auto *w : all)
        if (w->id != main) parents.insert(w->id, ids.contains(w->parent) && w->parent != w->id ? w->parent : main);
    // Each chain is walked until it meets one that is already known to end at the main agent.
    QSet<QString> rooted{main};
    for (const auto *w : all) {
        QString at = w->id;
        QList<QString> path;
        QSet<QString> visited;
        while (!rooted.contains(at) && !visited.contains(at)) {
            visited.insert(at);
            path << at;
            at = parents.value(at, main);
        }
        if (rooted.contains(at)) {
            for (const auto &id : path) rooted.insert(id);
        } else {
            // A loop: this one hangs under the main agent. The others it walked past are looked at in their own turn.
            parents[w->id] = main;
            rooted.insert(w->id);
        }
    }
    return parents;
}

/// With more than `foldAbove` workers under the main agent, the oldest finished ones whose whole subtree is finished
/// are hidden, `foldStep` at a time, until at most `foldAbove` are left.
QSet<QString> foldedAway(const QList<const Worker *> &all, const QString &main, const QHash<QString, QString> &parents, const Children &children)
{
    const int workers = int(all.size()) - 1;
    QSet<QString> hidden;
    if (workers <= foldAbove) return hidden;
    int excess = (workers - foldAbove + foldStep - 1) / foldStep * foldStep;
    QSet<QString> busy;
    for (const auto *w : all) {
        if (!w->live()) continue;
        for (QString at = w->id; !at.isEmpty() && !busy.contains(at); at = parents.value(at)) busy.insert(at);
    }
    for (const auto *w : all) {
        if (excess <= 0) break;
        if (w->id == main || busy.contains(w->id) || hidden.contains(w->id)) continue;
        // Its subtree, parents before children.
        QList<QString> subtree{w->id};
        for (int next = 0; next < subtree.size(); ++next) subtree += children.value(subtree[next]);
        // A subtree larger than what is still too many goes from its youngest, deepest end.
        for (int i = int(subtree.size()) - 1; i >= 0 && excess > 0; --i) {
            if (hidden.contains(subtree[i])) continue;
            hidden.insert(subtree[i]);
            --excess;
        }
    }
    return hidden;
}

struct Node {
    WorkersBox box;
    bool running = false;
    QList<int> children;
    QSizeF size{boxWidth, boxHeight}; // of its subtree
    qreal center = boxWidth / 2;      // where its own box's middle is in it
    QPointF place;                    // where its subtree starts in its parent's
    QList<QList<QPointF>> routes;     // the line to each child, from the start of this subtree
};

/// Without points that change nothing: repeated ones and those in the middle of a straight stretch.
QList<QPointF> simplified(const QList<QPointF> &points)
{
    QList<QPointF> out;
    for (const QPointF &p : points) {
        if (!out.isEmpty() && std::abs(out.last().x() - p.x()) < 0.5 && std::abs(out.last().y() - p.y()) < 0.5) continue;
        if (out.size() > 1) {
            const QPointF a = out[out.size() - 2], b = out.last();
            if ((a.x() == b.x() && b.x() == p.x()) || (a.y() == b.y() && b.y() == p.y())) {
                out.last() = p;
                continue;
            }
        }
        out << p;
    }
    return out;
}

/// Children go side by side under their parent, centred, and wrap into further rows when they are wider than
/// `columns` boxes. The rows after the first are reached by a rail at the left edge, so that no line crosses a box.
/// The children are already arranged.
void arrange(int index, QList<Node> &nodes)
{
    const QList<int> children = nodes[index].children;
    if (children.isEmpty()) return;
    const qreal limit = columns * boxWidth + (columns - 1) * gap;
    struct Row { QList<int> nodes; qreal width; };
    QList<Row> rows;
    for (int child : children) {
        const qreal width = nodes[child].size.width();
        if (!rows.isEmpty() && rows.last().width + gap + width <= limit) {
            rows.last().nodes << child;
            rows.last().width += gap + width;
        } else {
            rows << Row{{child}, width};
        }
    }
    const bool wrapped = rows.size() > 1;
    qreal widest = boxWidth;
    for (const Row &row : rows) widest = std::max(widest, row.width);
    const qreal width = wrapped ? rail + widest : widest;

    QList<qreal> tops;
    qreal y = boxHeight + rowGap, height = boxHeight;
    for (const Row &row : rows) {
        qreal x = wrapped ? rail : (width - row.width) / 2;
        qreal tallest = 0;
        tops << y;
        for (int child : row.nodes) {
            nodes[child].place = {x, y};
            x += nodes[child].size.width() + gap;
            tallest = std::max(tallest, nodes[child].size.height());
        }
        height = y + tallest;
        y = height + rowGap;
    }

    // The parent stands over the boxes of its first row.
    auto middle = [&](int child) { return nodes[child].place.x() + nodes[child].center; };
    qreal center = (middle(rows.first().nodes.first()) + middle(rows.first().nodes.last())) / 2;
    center = std::min(std::max(center, boxWidth / 2), width - boxWidth / 2);

    const qreal firstBus = boxHeight + rowGap / 2;
    QList<QList<QPointF>> routes;
    for (int r = 0; r < rows.size(); ++r) {
        for (int child : rows[r].nodes) {
            const qreal x = middle(child);
            QList<QPointF> points{{center, boxHeight}, {center, firstBus}};
            if (r > 0) {
                const qreal bus = tops[r] - rowGap / 2;
                points << QPointF(rail / 2, firstBus) << QPointF(rail / 2, bus) << QPointF(x, bus);
            } else {
                points << QPointF(x, firstBus);
            }
            points << QPointF(x, nodes[child].place.y());
            routes << simplified(points);
        }
    }
    nodes[index].routes = routes;
    nodes[index].size = {width, height};
    nodes[index].center = center;
}

} // namespace

QList<Worker> workersFromJson(const QJsonArray &array)
{
    static const QStringList kinds{"main", "subagent", "command"}, states{"running", "waiting", "done", "failed", "stopped"};
    QList<Worker> out;
    out.reserve(array.size());
    for (const auto &value : array) {
        const QJsonObject o = value.toObject();
        const int kind = int(kinds.indexOf(o.value("kind").toString())), state = int(states.indexOf(o.value("state").toString()));
        Worker w;
        w.id = o.value("id").toString();
        if (w.id.isEmpty() || kind < 0 || state < 0) continue;
        w.kind = WorkerKind(kind);
        w.state = WorkerState(state);
        w.parent = o.value("parent").toString();
        w.title = o.value("title").toString();
        w.role = o.value("role").toString();
        w.model = o.value("model").toString();
        w.activity = o.value("activity").toString();
        if (const auto v = o.value("started_at"); v.isString()) w.startedAt = parseTime(v);
        if (const auto v = o.value("ended_at"); v.isString()) w.endedAt = parseTime(v);
        out << w;
    }
    return out;
}

WorkersLayout layoutWorkers(const QList<Worker> &workers)
{
    QList<const Worker *> all;
    QSet<QString> seen;
    const Worker *main = nullptr;
    for (const auto &w : workers) {
        if (seen.contains(w.id)) continue;
        seen.insert(w.id);
        all << &w;
        if (w.id == QLatin1String("main")) main = &w;
    }
    if (all.isEmpty()) return {};
    if (!main) main = all.first();

    const auto parents = parentsOf(all, main->id);
    Children children;
    for (const auto *w : all)
        if (w != main) children[parents.value(w->id)] << w->id;
    const auto hidden = foldedAway(all, main->id, parents, children);

    QHash<QString, const Worker *> byId;
    for (const auto *w : all) byId.insert(w->id, w);
    // Counted at the nearest parent that is still shown.
    QHash<QString, int> folds;
    for (const auto *w : all) {
        if (!hidden.contains(w->id)) continue;
        QString p = parents.value(w->id, main->id);
        while (hidden.contains(p)) p = parents.value(p, main->id);
        ++folds[p];
    }

    // The shown tree, level by level: every node comes after its parent. No recursion, because nothing limits how
    // deep the logs say it goes.
    auto nodeFor = [](const Worker &w) {
        Node n;
        n.box.id = w.id;
        n.box.worker = w;
        n.running = w.state == WorkerState::Running;
        return n;
    };
    QList<Node> nodes{nodeFor(*main)};
    for (int next = 0; next < nodes.size(); ++next) {
        if (nodes[next].box.fold) continue;
        const QString id = nodes[next].box.id;
        // The fold box stands for the oldest ones, so it comes first.
        if (const int count = folds.value(id)) {
            Node n;
            n.box.id = "finished:" + id;
            n.box.fold = true;
            n.box.count = count;
            n.box.parent = id;
            nodes[next].children << int(nodes.size());
            nodes << n;
        }
        for (const auto &child : children.value(id)) {
            if (hidden.contains(child)) continue;
            nodes[next].children << int(nodes.size());
            nodes << nodeFor(*byId.value(child));
        }
    }
    for (int i = int(nodes.size()) - 1; i >= 0; --i) arrange(i, nodes);

    WorkersLayout out;
    QList<QPointF> origins(nodes.size(), QPointF(margin, margin));
    for (int i = 0; i < nodes.size(); ++i) {
        const Node &node = nodes[i];
        const QPointF origin = origins[i];
        WorkersBox box = node.box;
        box.frame = {origin.x() + node.center - boxWidth / 2, origin.y(), boxWidth, boxHeight};
        out.boxes << box;
        for (int c = 0; c < node.children.size(); ++c) {
            const int child = node.children[c];
            origins[child] = origin + nodes[child].place;
            WorkersLine line{node.box.id, nodes[child].box.id, {}, nodes[child].running};
            for (const QPointF &p : node.routes[c]) line.points << p + origin;
            out.lines << line;
        }
    }
    out.size = nodes.first().size + QSizeF(2 * margin, 2 * margin);
    return out;
}

static QPointF mainCorner(const WorkersLayout &layout) { return layout.boxes.isEmpty() ? QPointF() : layout.boxes.first().frame.topLeft(); }

WorkersViewport WorkersViewport::fit(const WorkersLayout &layout, const QSizeF &view)
{
    if (layout.size.width() <= 0 || view.width() <= 0 || view.height() <= 0) return {};
    const qreal scale = std::min({1.0, view.width() / layout.size.width(), view.height() / layout.size.height()});
    const qreal left = (view.width() - layout.size.width() * scale) / 2;
    const QPointF main = mainCorner(layout);
    return {scale, {left + main.x() * scale, main.y() * scale}};
}

WorkersViewport WorkersViewport::opening(const WorkersLayout &layout, const QSizeF &view)
{
    const WorkersViewport whole = fit(layout, view);
    if (whole.scale >= readable || layout.boxes.isEmpty()) return whole;
    const QRectF main = layout.boxes.first().frame;
    return {readable, {view.width() / 2 - main.width() * readable / 2, main.top() * readable}};
}

WorkersViewport WorkersViewport::zoomed(qreal factor, const QPointF &point, qreal fit) const
{
    const qreal next = std::min(std::max(scale * factor, std::min(smallest, fit)), largest);
    const qreal k = next / scale;
    return {next, point + (anchor - point) * k};
}

QPointF WorkersViewport::offset(const WorkersLayout &layout) const { return anchor - mainCorner(layout) * scale; }

QString workerDuration(const Worker &worker, const QDateTime &now)
{
    if (!worker.startedAt.isValid()) return {};
    const QDateTime end = worker.endedAt.isValid() ? worker.endedAt : worker.live() ? now : QDateTime();
    if (!end.isValid()) return {};
    const qint64 seconds = std::max<qint64>(0, worker.startedAt.secsTo(end));
    if (seconds < 60) return QString("%1s").arg(seconds);
    if (seconds < 3600) return QString("%1m").arg(seconds / 60);
    return QString("%1h %2m").arg(seconds / 3600).arg(seconds % 3600 / 60);
}

QString workerSubtitle(const Worker &worker, const QDateTime &now)
{
    QStringList parts;
    if (worker.kind == WorkerKind::Command) parts << "Background";
    else if (!worker.model.isEmpty()) parts << modelLabel(worker.model);
    if (const QString time = workerDuration(worker, now); !time.isEmpty()) parts << time;
    return parts.join(QStringLiteral(" \u00b7 "));
}

QString workerStateWord(WorkerState state)
{
    switch (state) {
    case WorkerState::Running: return "Running";
    case WorkerState::Waiting: return "Waiting for you";
    case WorkerState::Done: return "Done";
    case WorkerState::Failed: return "Failed";
    case WorkerState::Stopped: return "Stopped";
    }
    return {};
}

QString workerStatus(const Worker &worker)
{
    return worker.live() && !worker.activity.isEmpty() ? worker.activity : workerStateWord(worker.state);
}

QString workerAccessibleName(const Worker &worker, const QString &parentTitle)
{
    QStringList parts{worker.title, workerStateWord(worker.state).toLower()};
    if (!parentTitle.isEmpty()) parts << "started by " + parentTitle;
    return parts.join(", ");
}

} // namespace sy
