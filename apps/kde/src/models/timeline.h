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

/// A piece of a lane, in seconds since 1970: it stays where it is while the span moves on.
struct LanePiece {
    double from = 0, to = 0;
    QString kind;
    int index = 0; ///< in Core's answer; of the longest where several are one
    int waits = 1;     ///< that were joined into this one
    double waited = 0; ///< of several: how long without what lies between them
    bool operator==(const LanePiece &) const = default;
};

/// Where a time lies on the axis, from 0 to 1. A break, a long time with nothing to show, has a fixed narrow width.
struct TimeAxis {
    struct Break {
        double from = 0, to = 0; ///< seconds since 1970
        double x = 0, width = 0; ///< on the axis
        bool holds(double a, double b) const { return a >= from && b <= to; }
        bool operator==(const Break &) const = default;
    };
    double from = 0, to = 0;
    QList<Break> breaks; ///< in the order of time, apart from each other
    double scale = 0;    ///< of the axis for a second outside the breaks
    bool fitted = false; ///< the pieces are as Core joined them for this picture

    TimeAxis() = default;
    /// `each` is the wanted width of a break. All together have at most a third of the axis.
    TimeAxis(double from, double to, const QList<QPair<double, double>> &breaks, double each);
    double place(double time) const;
    double time(double place) const;
    const Break *breakAt(double place) const;
    bool operator==(const TimeAxis &) const = default;
};

/// The pieces as they are drawn on `width` pixels: what is too narrow to be read is part of what is beside it, never a
/// wait. Waits close to each other are one, which takes in no more other time than was waited in it, or than the least width
/// of a wait has room for. Pieces that Core has fitted stay as they are.
QList<LanePiece> barOf(const QList<LanePiece> &pieces, const TimeAxis &axis, double width);
/// A wait is never narrower.
inline constexpr double narrowestWait = 6;

class TimelineController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool loaded READ loaded NOTIFY changed)
    Q_PROPERTY(sy::PlanRows *lanes READ lanes CONSTANT)
    /// "6h", "24h", "7d", "30d" or "custom" (dragged).
    Q_PROPERTY(QString span READ span WRITE setSpan NOTIFY changed)
    /// {time: TimeAxis, breaks: [{x, width, tip}], ticks: [{x, text, kind, line?}], kinds: [string]}; x and width from 0 to 1.
    /// `line` is where the time of a label is that had to move aside. `kinds` are those that are in the picture.
    Q_PROPERTY(QVariantMap axis READ axis NOTIFY changed)
    Q_PROPERTY(QString sentence READ sentence NOTIFY changed)
    Q_PROPERTY(QString longest READ longest NOTIFY changed)
    /// "2 agents ran for under a minute."; empty without such. toggleShort() lists them after the others.
    Q_PROPERTY(QString shortWords READ shortWords NOTIFY changed)
    Q_PROPERTY(bool shortOpen READ shortOpen NOTIFY changed)
    Q_PROPERTY(QString note READ note NOTIFY changed)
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
    QVariantMap axis() const { return m_axis; }
    QString sentence() const;
    QString longest() const;
    QString shortWords() const;
    bool shortOpen() const { return m_shortOpen; }
    QString note() const;
    QString problem() const { return m_problem; }
    QVariantMap picked() const { return m_picked; }

    /// The pixels the time axis has: what one stands for goes to Core.
    /// `letters` is how much larger than usual they are written.
    Q_INVOKABLE void setWidth(int pixels, double letters = 1);
    /// Shows the agents with next to nothing one by one, or as one line again.
    Q_INVOKABLE void toggleShort();
    /// A span dragged over the axis, as two places from 0 to 1.
    Q_INVOKABLE void zoom(double from, double to);
    /// Keeps what is at a place of a lane, as `at` says it.
    Q_INVOKABLE void pick(const QString &session, double x);
    /// Keeps the piece after the one that is kept of this lane, or before it.
    Q_INVOKABLE void step(const QString &session, int by);
    /// The words for a place of a lane, x from 0 to 1: the piece and what happened in it. Beside the bar, or for no
    /// lane, only a break has words.
    Q_INVOKABLE QString at(const QString &session, double x) const;
    QVariantList barOf(const QString &session) const; ///< [{kind, x, width}]
    Q_INVOKABLE void unpick();
    Q_INVOKABLE void open(const QString &session);
    /// The pointer is over the lanes: what arrives waits, so nothing moves under it.
    Q_INVOKABLE void hold(bool on);
    /// A drag over the axis: nothing moves until it ends, however long it rests.
    Q_INVOKABLE void drag(bool on);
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
    void take(const QJsonObject &answer, const QDateTime &from);
    bool dated() const; ///< the axis has more than one day
    QList<LanePiece> drawnOf(const QString &session) const;
    QString words(const QString &session, const LanePiece &piece) const;
    const LanePiece *pieceAt(const QList<LanePiece> &pieces, double x) const;
    void keep(const QString &session, const QString &text, double time); ///< as picked
    void showLater(); ///< what arrived while the picture was held, unless it still is
    void letGo();     ///< without showing it
    /// A lane's pieces, kept while Core says the same.
    struct Drawn {
        QJsonArray given;
        QVariant pieces;
        double first = 0, last = 0, all = 0; ///< when it began and ended, and how long its pieces are
    };
    QHash<QString, Drawn> m_drawn;
    QHash<QString, QJsonObject> m_lane; ///< Core's answer by agent

    RpcFunction m_rpc;
    PlanController::SessionLookup m_session;
    std::function<QDateTime()> m_now;
    bool m_supported = false, m_shown = false, m_held = false, m_dragged = false;
    QString m_span = "24h", m_problem;
    QDateTime m_from, m_to; ///< of a dragged span
    TimeAxis m_time;
    bool m_shortOpen = false;
    int m_short = 0;      ///< agents of under a minute
    double m_begins = 0;  ///< of the axis
    QDateTime m_shownFrom; ///< the beginning asked for of what is shown
    double m_pickedAt = 0; ///< the middle of the piece that is kept
    double m_letters = 1;
    int m_readWidth = 0; ///< that the last reading was asked for
    int m_width = 800, m_asked = 0, m_taken = 0, m_first = 0; ///< m_first: the first reading of this span
    QJsonObject m_answer;
    std::optional<std::pair<QJsonObject, QDateTime>> m_later; ///< arrived while the pointer was over the lanes
    std::optional<QString> m_laterProblem; ///< likewise; empty when a later reading went well
    QVariantMap m_axis, m_picked;
    PlanRows m_lanes;
    QTimer m_resized; ///< reads again when the axis has another width for a moment
    QTimer m_poll, m_release; ///< m_release: a resting pointer holds the picture only so long
};

} // namespace sy

Q_DECLARE_METATYPE(sy::TimeAxis)
Q_DECLARE_METATYPE(sy::LanePiece)
