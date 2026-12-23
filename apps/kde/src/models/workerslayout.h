// Where every box and line of the workers diagram goes, and the words on a box. No window: the rules are those of
// docs/superpowers/specs/2026-12-23-workers-diagram-design.md, "Layout rules", the same in every app.
#pragma once

#include <QDateTime>
#include <QJsonArray>
#include <QList>
#include <QPointF>
#include <QRectF>
#include <QString>

namespace sy {

enum class WorkerKind { Main, Subagent, Command };
enum class WorkerState { Running, Waiting, Done, Failed, Stopped };

/// One agent, subagent or background command, as `sessions.workers` reports it.
struct Worker {
    QString id, parent, title, role, model, activity; // parent, role, model and activity are empty when null
    WorkerKind kind = WorkerKind::Subagent;
    WorkerState state = WorkerState::Running;
    QDateTime startedAt, endedAt;
    bool live() const { return state == WorkerState::Running || state == WorkerState::Waiting; }
};

/// A worker of a kind or state this version does not know is left out, not the whole picture.
QList<Worker> workersFromJson(const QJsonArray &array);

/// One box: a worker, or the finished ones of one parent, folded away.
struct WorkersBox {
    QString id;
    bool fold = false;
    int count = 0;    // fold: how many
    QString parent;   // fold: whose
    Worker worker;    // otherwise
    QRectF frame;
};

/// From a parent's lower edge to a child's upper edge, in right angles.
struct WorkersLine {
    QString from, to;
    QList<QPointF> points;
    bool running = false; // the box it leads to is running
};

struct WorkersLayout {
    QList<WorkersBox> boxes; // the main agent first, every parent before its children
    QList<WorkersLine> lines;
    QSizeF size;
};

/// `workers` in Core's order: by start, the main agent first.
WorkersLayout layoutWorkers(const QList<Worker> &workers);

/// How the diagram lies in the panel: its scale, and where the main agent's box is, so that new work never moves it.
struct WorkersViewport {
    qreal scale = 1;
    QPointF anchor;

    /// Everything, centred, and never larger than it is.
    static WorkersViewport fit(const WorkersLayout &layout, const QSizeF &view);
    /// How the diagram opens: fitted, but a picture too large to read that way starts at the main box, centred at the top.
    static WorkersViewport opening(const WorkersLayout &layout, const QSizeF &view);
    /// Zoomed with `point` of the view staying where it is.
    WorkersViewport zoomed(qreal factor, const QPointF &point, qreal fit) const;
    WorkersViewport moved(const QPointF &by) const { return {scale, anchor + by}; }
    /// Where the picture's top left corner is in the view.
    QPointF offset(const WorkersLayout &layout) const;
    bool operator==(const WorkersViewport &o) const { return scale == o.scale && anchor == o.anchor; }
};

/// "40s", "6m", "1h 12m": how long it has run, or ran. Empty when that is not known.
QString workerDuration(const Worker &worker, const QDateTime &now);
/// The model (or "Background" for a command) and the time.
QString workerSubtitle(const Worker &worker, const QDateTime &now);
/// What it does now, or in words how it stands.
QString workerStatus(const Worker &worker);
QString workerStateWord(WorkerState state);
QString workerAccessibleName(const Worker &worker, const QString &parentTitle);

} // namespace sy
