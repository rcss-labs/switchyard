// The timeline (docs/api.md, "Timeline"): what every agent did, from the states Core recorded. Read only while it is on
// screen. Names and texts are agents' texts: plain, never markup.
#pragma once

#include <QHash>
#include <QJsonArray>
#include <QJsonObject>
#include <QTimer>
#include <QVariantMap>

#include "models/plan.h" // PlanRows: rows by key, only what differs changes

namespace sy {

/// A piece or a mark of a lane, in seconds since 1970: it stays where it is while the span moves on.
struct LanePiece {
    double from = 0, to = 0;
    QString kind;
    int index = 0; ///< in Core's answer
    bool operator==(const LanePiece &) const = default;
};
struct LaneMark {
    double at = 0, end = 0; ///< end 0 when it is a moment
    QString kind;
    int index = 0;
    int count = 1; ///< how many it stands for
    bool operator==(const LaneMark &) const = default;
};

/// Where a time lies on the axis, from 0 to 1. A break, a long time with nothing to show, has a fixed narrow width.
struct TimeAxis {
    struct Break {
        double from = 0, to = 0; ///< seconds since 1970
        double x = 0, width = 0; ///< on the axis
        bool operator==(const Break &) const = default;
    };
    double from = 0, to = 0;
    QList<Break> breaks; ///< in the order of time, apart from each other
    double scale = 0;    ///< of the axis for a second outside the breaks

    TimeAxis() = default;
    /// `each` is the wanted width of a break. All together have at most a third of the axis.
    TimeAxis(double from, double to, const QList<QPair<double, double>> &breaks, double each);
    double place(double time) const;
    double time(double place) const;
    const Break *breakAt(double place) const;
    bool operator==(const TimeAxis &) const = default;
};

class TimelineController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool loaded READ loaded NOTIFY changed)
    Q_PROPERTY(sy::PlanRows *lanes READ lanes CONSTANT)
    /// "6h", "24h", "7d", "30d" or "custom" (dragged).
    Q_PROPERTY(QString span READ span WRITE setSpan NOTIFY changed)
    Q_PROPERTY(bool onlyWaited READ onlyWaited WRITE setOnlyWaited NOTIFY changed)
    /// {time: TimeAxis, gaps: [{x, width}], atOnce: [{x, width, working, waiting}], most, ticks: [{x, text, tip}]}; x and
    /// width from 0 to 1.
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
    /// `letters` is how much larger than usual they are written.
    Q_INVOKABLE void setWidth(int pixels, double letters = 1);
    /// Shows the agents with next to nothing one by one, or as one line again.
    Q_INVOKABLE void toggleShort();
    /// A span dragged over the axis, as two places from 0 to 1.
    Q_INVOKABLE void zoom(double from, double to);
    Q_INVOKABLE void pick(const QString &session, int piece);
    /// What is at a place of a lane: x and y from 0 to 1, `pixel` the width of one pixel. {tip, index}; index is
    /// -1 where there is no piece.
    Q_INVOKABLE QVariantMap at(const QString &session, double x, double y, double pixel) const;
    QVariantList piecesOf(const QString &session) const; ///< [{index, kind, x, width, tip}]
    QVariantList marksOf(const QString &session) const;  ///< [{kind, x, width, tip}]
    Q_INVOKABLE void unpick();
    Q_INVOKABLE void open(const QString &session);
    /// The pointer is over the lanes: what arrives waits, so nothing moves under it.
    Q_INVOKABLE void hold(bool on);
    void setClock(std::function<QDateTime()> clock) { m_now = std::move(clock); }
    void setEvery(int ms) { m_poll.setInterval(ms); }
    void setHold(int ms) { m_release.setInterval(ms); }

signals:
    void changed();
    void pickedChanged();
    void agentRequested(const QString &id);

private:
    void read();
    void rebuild();
    void rebuildAxis();
    QVariantList ticks() const;
    void take(const QJsonObject &answer);
    bool dated() const; ///< the axis has more than one day
    QString pieceTip(const QJsonObject &piece) const;
    QString markTip(const QJsonObject &mark) const;
    /// A lane's pieces and marks, kept while Core says the same.
    struct Drawn {
        QJsonArray pieces, marks;
        QVariant piecesValue, marksValue;
        double first = 0;
    };
    QHash<QString, Drawn> m_drawn;
    QHash<QString, QJsonObject> m_lane; ///< Core's answer by agent

    RpcFunction m_rpc;
    PlanController::SessionLookup m_session;
    std::function<QDateTime()> m_now;
    bool m_supported = false, m_shown = false, m_onlyWaited = false, m_held = false;
    QString m_span = "24h", m_problem, m_sentence;
    QDateTime m_from, m_to; ///< of a dragged span
    TimeAxis m_time;
    bool m_shortOpen = false;
    double m_letters = 1;
    int m_readWidth = 0; ///< that the last reading was asked for
    int m_width = 800, m_asked = 0, m_taken = 0, m_first = 0; ///< m_first: the first reading of this span
    QJsonObject m_answer;
    std::optional<QJsonObject> m_later; ///< arrived while the pointer was over the lanes
    QVariantMap m_axis, m_picked;
    PlanRows m_lanes;
    QTimer m_resized; ///< reads again when the axis has another width for a moment
    QTimer m_poll, m_release; ///< m_release: a resting pointer holds the picture only so long
};

} // namespace sy

Q_DECLARE_METATYPE(sy::TimeAxis)
Q_DECLARE_METATYPE(sy::LanePiece)
Q_DECLARE_METATYPE(sy::LaneMark)
