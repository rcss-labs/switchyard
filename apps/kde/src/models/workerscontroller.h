// What the Workers panel shows. It asks Core only while an agent is watched, which is as long as the panel is open.
// An answer that did not change is not read, laid out or drawn again.
#pragma once

#include <QAbstractListModel>
#include <QJsonValue>
#include <QSet>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "models/insightcontrollers.h"
#include "models/workerslayout.h"

namespace sy {

/// The boxes, updated in place: a box that is already there stays the same item on screen.
class WorkerBoxModel : public QAbstractListModel {
    Q_OBJECT
public:
    struct Row {
        QString id, title, subtitle, status, state, kind, accessibleName;
        bool fold = false;
        QRectF frame;
        bool operator==(const Row &) const = default;
    };
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;
    void setRows(const QList<Row> &rows);

private:
    QList<Row> m_rows;
};

class WorkersController : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString phase READ phase NOTIFY phaseChanged) // loading, loaded, unsupported, coreTooOld, failed
    Q_PROPERTY(QString error READ error NOTIFY phaseChanged)
    Q_PROPERTY(sy::WorkerBoxModel *boxes READ boxes CONSTANT)
    /// The agent alone: nothing works for it.
    Q_PROPERTY(bool alone READ alone NOTIFY layoutChanged)
    /// The box of the main agent, in the picture.
    Q_PROPERTY(QRectF mainFrame READ mainFrame NOTIFY layoutChanged)
    Q_PROPERTY(qreal scale READ scale NOTIFY viewportChanged)
    Q_PROPERTY(QPointF offset READ offset NOTIFY viewportChanged)
    Q_PROPERTY(QString selected READ selected NOTIFY selectionChanged)
    /// {title, subtitle, role, stateWord, state, kind} of the selected box, empty when none is.
    Q_PROPERTY(QVariantMap selectedWorker READ selectedWorker NOTIFY selectionChanged)
    /// {task, steps: [{time, text}]}, empty until Core has answered.
    Q_PROPERTY(QVariantMap detail READ detail NOTIFY detailChanged)
public:
    explicit WorkersController(RpcFunction rpc, QObject *parent = nullptr);

    /// The agent whose panel is open, or "" when none is: then Core is not asked.
    void watch(const QString &agent);
    /// Asks now; the next question follows two seconds after the answer.
    void refresh();
    /// While the window is out of sight Core is not asked; the picture and what the owner did with it stay.
    void setPaused(bool paused);
    void setInterval(int ms) { m_poll.setInterval(ms); }
    void setClock(std::function<QDateTime()> clock) { m_clock = std::move(clock); }

    QString phase() const { return m_phase; }
    QString error() const { return m_error; }
    WorkerBoxModel *boxes() { return &m_boxes; }
    bool alone() const { return m_layout.boxes.size() == 1; }
    QRectF mainFrame() const { return m_layout.boxes.isEmpty() ? QRectF() : m_layout.boxes.first().frame; }
    const WorkersLayout &layout() const { return m_layout; }
    int layoutsMade() const { return m_layoutsMade; }

    Q_INVOKABLE void setViewSize(qreal width, qreal height);
    qreal scale() const { return m_viewport.scale; }
    QPointF offset() const { return m_viewport.offset(m_layout); }
    Q_INVOKABLE void pan(qreal dx, qreal dy);
    /// Zoomed with the point (x, y) of the view staying where it is.
    Q_INVOKABLE void zoomAround(qreal factor, qreal x, qreal y);
    Q_INVOKABLE void zoomStep(qreal factor) { zoomAround(factor, m_view.width() / 2, m_view.height() / 2); }
    Q_INVOKABLE void fitAll();
    /// The id of the worker box at a point of the view, or "".
    Q_INVOKABLE QString boxAt(qreal x, qreal y) const;

    QString selected() const { return m_selected; }
    QVariantMap selectedWorker() const { return m_selectedWorker; }
    QVariantMap detail() const { return m_detail; }
    /// Opens the details of a box, or closes them.
    Q_INVOKABLE void select(const QString &id);

signals:
    void phaseChanged();
    void layoutChanged();
    void viewportChanged();
    void selectionChanged();
    void detailChanged();

private:
    void show(const QString &phase, const QString &error = {});
    void answered(const RpcResult &result);
    void rebuild();
    void updateRows();
    void updateSelected();
    void updateViewport();
    void loadDetail();
    Worker const *worker(const QString &id) const;

    RpcFunction m_rpc;
    std::function<QDateTime()> m_clock = [] { return QDateTime::currentDateTimeUtc(); };
    QTimer m_poll, m_tick;
    QString m_agent, m_watched, m_phase = QStringLiteral("loading"), m_error, m_selected;
    std::optional<QJsonValue> m_answer; // the workers as Core last sent them
    QList<Worker> m_workers;
    WorkersLayout m_layout;
    int m_layoutsMade = 0, m_generation = 0;
    WorkerBoxModel m_boxes;
    QSizeF m_view;
    WorkersViewport m_viewport;
    QPointF m_drawnAt; // the offset that was last told
    bool m_paused = false;
    bool m_held = false;    // moved or zoomed by the owner: the picture no longer moves by itself
    bool m_showsAll = false; // "Fit" was pressed
    QVariantMap m_selectedWorker, m_detail;
};

} // namespace sy
