// The timeline (docs/api.md, "Timeline"): what every agent did, from the states Core recorded. Read only while it is on
// screen. Names and texts are agents' texts: plain, never markup.
#pragma once

#include <QJsonObject>
#include <QTimer>
#include <QVariantMap>

#include "models/plan.h" // PlanRows: rows by key, only what differs changes

namespace sy {

class TimelineController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool loaded READ loaded NOTIFY changed)
    Q_PROPERTY(sy::PlanRows *lanes READ lanes CONSTANT)
    /// "6h", "24h", "7d", "30d" or "custom" (dragged).
    Q_PROPERTY(QString span READ span WRITE setSpan NOTIFY changed)
    Q_PROPERTY(bool onlyWaited READ onlyWaited WRITE setOnlyWaited NOTIFY changed)
    /// {gaps: [{x, width}], atOnce: [{x, width, working, waiting}], most, ticks: [{x, text}]}; x and width from 0 to 1.
    Q_PROPERTY(QVariantMap axis READ axis NOTIFY changed)
    Q_PROPERTY(QString sentence READ sentence NOTIFY changed)
    /// The waits added up over the agents, which the sentence does not say.
    Q_PROPERTY(QString sentenceTip READ sentenceTip NOTIFY changed)
    Q_PROPERTY(QString since READ since NOTIFY changed)
    Q_PROPERTY(QStringList notes READ notes NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    /// The piece clicked: {session, title, text, open}; empty when none.
    Q_PROPERTY(QVariantMap picked READ picked NOTIFY pickedChanged)
public:
    TimelineController(RpcFunction rpc, PlanController::SessionLookup session, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    void setShown(bool shown);
    bool loaded() const { return !m_answer.isEmpty(); }
    PlanRows *lanes() { return &m_lanes; }
    QString span() const { return m_span; }
    void setSpan(const QString &span);
    bool onlyWaited() const { return m_onlyWaited; }
    void setOnlyWaited(bool on);
    QVariantMap axis() const { return m_axis; }
    QString sentence() const { return m_sentence; }
    QString sentenceTip() const;
    QString since() const;
    QStringList notes() const;
    QString problem() const { return m_problem; }
    QVariantMap picked() const { return m_picked; }

    /// The pixels the time axis has: what one stands for goes to Core.
    Q_INVOKABLE void setWidth(int pixels);
    /// A span dragged over the axis, as two places from 0 to 1.
    Q_INVOKABLE void zoom(double from, double to);
    Q_INVOKABLE void pick(const QString &session, int piece);
    Q_INVOKABLE void unpick();
    Q_INVOKABLE void open(const QString &session);
    /// The pointer is over the lanes: what arrives waits, so nothing moves under it.
    Q_INVOKABLE void hold(bool on);
    void setClock(std::function<QDateTime()> clock) { m_now = std::move(clock); }
    void setEvery(int ms) { m_poll.setInterval(ms); }

signals:
    void changed();
    void pickedChanged();
    void agentRequested(const QString &id);

private:
    void read();
    void rebuild();

    RpcFunction m_rpc;
    PlanController::SessionLookup m_session;
    std::function<QDateTime()> m_now;
    bool m_supported = false, m_shown = false, m_onlyWaited = false, m_held = false;
    QString m_span = "24h", m_problem, m_sentence;
    QDateTime m_from, m_to; ///< of a dragged span
    int m_width = 800, m_asked = 0;
    QJsonObject m_answer;
    std::optional<QJsonObject> m_later; ///< arrived while the pointer was over the lanes
    QVariantMap m_axis, m_picked;
    PlanRows m_lanes;
    QTimer m_poll;
};

} // namespace sy
