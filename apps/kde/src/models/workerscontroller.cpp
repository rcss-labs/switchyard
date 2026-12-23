#include "models/workerscontroller.h"

#include <QJsonArray>
#include <algorithm>

#include "client/wire.h"

namespace sy {

namespace {
enum Role { IdRole = Qt::UserRole + 1, TitleRole, SubtitleRole, StatusRole, StateRole, KindRole, NameRole, FoldRole, BoxXRole, BoxYRole };
const QStringList stateNames{"running", "waiting", "done", "failed", "stopped"};
const QStringList kindNames{"main", "subagent", "command"};
}

QVariant WorkerBoxModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size()) return {};
    const Row &r = m_rows[index.row()];
    switch (role) {
    case IdRole: return r.id;
    case TitleRole: return r.title;
    case SubtitleRole: return r.subtitle;
    case StatusRole: return r.status;
    case StateRole: return r.state;
    case KindRole: return r.kind;
    case NameRole: return r.accessibleName;
    case FoldRole: return r.fold;
    case BoxXRole: return r.frame.x();
    case BoxYRole: return r.frame.y();
    }
    return {};
}

QHash<int, QByteArray> WorkerBoxModel::roleNames() const
{
    return {{IdRole, "boxId"}, {TitleRole, "title"}, {SubtitleRole, "subtitle"}, {StatusRole, "status"}, {StateRole, "workerState"},
            {KindRole, "kind"}, {NameRole, "accessibleName"}, {FoldRole, "fold"}, {BoxXRole, "boxX"}, {BoxYRole, "boxY"}};
}

void WorkerBoxModel::setRows(const QList<Row> &rows)
{
    QSet<QString> wanted;
    for (const auto &r : rows) wanted.insert(r.id);
    for (int i = int(m_rows.size()) - 1; i >= 0; --i) {
        if (wanted.contains(m_rows[i].id)) continue;
        beginRemoveRows({}, i, i);
        m_rows.removeAt(i);
        endRemoveRows();
    }
    QSet<QString> present;
    for (const auto &r : std::as_const(m_rows)) present.insert(r.id);
    for (int i = 0; i < rows.size(); ++i) {
        if (i < m_rows.size() && m_rows[i].id == rows[i].id) {
            if (m_rows[i] == rows[i]) continue;
            m_rows[i] = rows[i];
            emit dataChanged(index(i), index(i));
            continue;
        }
        // Ids come from logs and may repeat (a worker named like a fold box), so the search ends with the list.
        int from = i + 1;
        if (present.contains(rows[i].id))
            while (from < m_rows.size() && m_rows[from].id != rows[i].id) ++from;
        if (present.contains(rows[i].id) && from < m_rows.size()) {
            beginMoveRows({}, from, from, {}, i);
            m_rows.move(from, i);
            endMoveRows();
            --i; // compare it where it is now
            continue;
        }
        beginInsertRows({}, i, i);
        m_rows.insert(i, rows[i]);
        present.insert(rows[i].id);
        endInsertRows();
    }
    // What is left over once every row is in its place, which only a repeated id can cause.
    if (m_rows.size() > rows.size()) {
        beginRemoveRows({}, int(rows.size()), int(m_rows.size()) - 1);
        m_rows.resize(rows.size());
        endRemoveRows();
    }
}

WorkersController::WorkersController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc))
{
    m_poll.setInterval(2000);
    m_poll.setSingleShot(true);
    connect(&m_poll, &QTimer::timeout, this, &WorkersController::refresh);
    // The times move on without asking Core.
    m_tick.setInterval(1000);
    connect(&m_tick, &QTimer::timeout, this, &WorkersController::updateRows);
}

void WorkersController::watch(const QString &agent)
{
    if (agent == m_watched) return;
    m_watched = agent;
    ++m_generation; // an answer that is still on its way is for nobody
    m_poll.stop();
    m_tick.stop();
    if (agent.isEmpty()) return;
    // Each opening starts from the fitted picture and with no details.
    m_held = m_showsAll = false;
    select({});
    if (agent != m_agent) {
        m_agent = agent;
        m_answer.reset();
        m_workers.clear();
        rebuild();
        show("loading");
    } else if (m_phase != QLatin1String("loaded")) {
        show("loading");
    }
    updateViewport();
    updateRows();
    if (m_paused) return;
    m_tick.start();
    refresh();
}

void WorkersController::setPaused(bool paused)
{
    if (paused == m_paused) return;
    m_paused = paused;
    if (paused) {
        m_poll.stop();
        m_tick.stop();
    } else if (!m_watched.isEmpty()) {
        updateRows();
        m_tick.start();
        refresh();
    }
}

void WorkersController::refresh()
{
    if (m_watched.isEmpty() || m_paused) return;
    m_poll.stop();
    const int generation = m_generation;
    m_rpc("sessions.workers", {{"id", m_watched}}, [this, generation](const RpcResult &result) {
        if (generation != m_generation) return;
        answered(result);
        if (m_paused) m_poll.stop();
    });
}

void WorkersController::answered(const RpcResult &result)
{
    if (!result.ok) {
        if (result.errorCode == error_code::MethodNotFound) {
            m_tick.stop();
            show("coreTooOld");
            return; // it will not learn the call by being asked again
        }
        if (m_workers.isEmpty()) show("failed", result.errorMessage); // a picture that is there stays
    } else {
        const QJsonObject answer = result.result.toObject();
        show(answer.value("supported").toBool() ? "loaded" : "unsupported");
        // The same answer again changes nothing, so nothing is read, laid out or drawn again.
        const QJsonValue workers = answer.value("workers");
        if (!m_answer || *m_answer != workers) {
            m_answer = workers;
            m_workers = workersFromJson(workers.toArray());
            rebuild();
        }
        loadDetail();
    }
    m_poll.start();
}

void WorkersController::show(const QString &phase, const QString &error)
{
    if (m_phase == phase && m_error == error) return;
    m_phase = phase;
    m_error = error;
    emit phaseChanged();
}

void WorkersController::rebuild()
{
    m_layout = layoutWorkers(m_workers);
    if (!m_workers.isEmpty()) ++m_layoutsMade;
    updateViewport();
    updateRows();
    updateSelected();
    emit layoutChanged();
}

void WorkersController::updateRows()
{
    const QDateTime now = m_clock();
    QHash<QString, QString> titles, parents;
    for (const auto &b : std::as_const(m_layout.boxes))
        if (!b.fold) titles.insert(b.id, b.worker.title);
    for (const auto &l : std::as_const(m_layout.lines)) parents.insert(l.to, l.from);
    QList<WorkerBoxModel::Row> rows;
    rows.reserve(m_layout.boxes.size());
    for (const auto &b : std::as_const(m_layout.boxes)) {
        WorkerBoxModel::Row row;
        row.id = b.id;
        row.fold = b.fold;
        row.frame = b.frame;
        if (b.fold) {
            row.title = QString("+%1 finished").arg(b.count);
            row.accessibleName = QString("%1 finished workers, started by %2").arg(b.count).arg(titles.value(b.parent));
        } else {
            row.title = b.worker.title;
            row.subtitle = workerSubtitle(b.worker, now);
            row.status = workerStatus(b.worker);
            row.state = stateNames.at(int(b.worker.state));
            row.kind = kindNames.at(int(b.worker.kind));
            row.accessibleName = workerAccessibleName(b.worker, titles.value(parents.value(b.id)));
        }
        rows << row;
    }
    m_boxes.setRows(rows);
    if (!m_selected.isEmpty()) updateSelected(); // its time moves on too
}

const Worker *WorkersController::worker(const QString &id) const
{
    const auto it = std::find_if(m_workers.cbegin(), m_workers.cend(), [&](const Worker &w) { return w.id == id; });
    return it == m_workers.cend() ? nullptr : &*it;
}

void WorkersController::updateSelected()
{
    QVariantMap next;
    if (const Worker *w = worker(m_selected))
        next = {{"id", w->id}, {"title", w->title}, {"subtitle", workerSubtitle(*w, m_clock())}, {"role", w->role}, {"stateWord", workerStateWord(w->state)},
                {"state", stateNames.at(int(w->state))}, {"kind", kindNames.at(int(w->kind))}};
    if (next == m_selectedWorker) return;
    m_selectedWorker = next;
    emit selectionChanged();
}

void WorkersController::select(const QString &id)
{
    if (id == m_selected) return;
    m_selected = id;
    if (!m_detail.isEmpty()) {
        m_detail.clear();
        emit detailChanged();
    }
    m_selectedWorker.clear();
    updateSelected();
    emit selectionChanged();
    loadDetail();
}

void WorkersController::loadDetail()
{
    if (m_watched.isEmpty() || m_selected.isEmpty()) return;
    const QString agent = m_watched, id = m_selected;
    m_rpc("sessions.worker", {{"id", agent}, {"worker", id}}, [this, agent, id](const RpcResult &result) {
        if (!result.ok || agent != m_watched || id != m_selected) return;
        const QJsonObject o = result.result.toObject();
        QVariantList steps;
        for (const auto &v : o.value("steps").toArray()) {
            const QJsonObject step = v.toObject();
            const QDateTime at = step.value("at").isString() ? parseTime(step.value("at")) : QDateTime();
            steps << QVariantMap{{"time", at.isValid() ? at.toLocalTime().toString("HH:mm:ss") : QString()}, {"text", step.value("text").toString()}};
        }
        const QVariantMap next{{"task", o.value("task").toString()}, {"steps", steps}};
        if (next == m_detail) return;
        m_detail = next;
        emit detailChanged();
    });
}

void WorkersController::updateViewport()
{
    const WorkersViewport next = m_held     ? m_viewport
                                 : m_showsAll ? WorkersViewport::fit(m_layout, m_view)
                                              : WorkersViewport::opening(m_layout, m_view);
    // The main box stays where it is in the view, but its place in the picture may have moved.
    const bool moved = !(next == m_viewport) || next.offset(m_layout) != m_drawnAt;
    m_viewport = next;
    m_drawnAt = next.offset(m_layout);
    if (moved) emit viewportChanged();
}

void WorkersController::setViewSize(qreal width, qreal height)
{
    const QSizeF next(width, height);
    if (next == m_view) return;
    // A picture the owner holds stays in the middle when the panel is filled or the window resized.
    if (m_held) m_viewport = m_viewport.moved({(width - m_view.width()) / 2, 0});
    m_view = next;
    updateViewport();
}

void WorkersController::pan(qreal dx, qreal dy)
{
    m_held = true;
    m_viewport = m_viewport.moved({dx, dy});
    updateViewport();
}

void WorkersController::zoomAround(qreal factor, qreal x, qreal y)
{
    m_viewport = m_viewport.zoomed(factor, {x, y}, WorkersViewport::fit(m_layout, m_view).scale);
    m_held = true;
    updateViewport();
}

void WorkersController::fitAll()
{
    m_held = false;
    m_showsAll = true;
    updateViewport();
}

QString WorkersController::boxAt(qreal x, qreal y) const
{
    const QPointF at = (QPointF(x, y) - offset()) / m_viewport.scale;
    for (const auto &b : m_layout.boxes)
        if (!b.fold && b.frame.contains(at)) return b.id;
    return {};
}

} // namespace sy
