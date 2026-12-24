#include "models/timeline.h"

#include <QJsonArray>
#include <QLocale>
#include <QTimeZone>
#include <algorithm>

#include "models/spelled.h"

namespace sy {

namespace {
QDateTime timeOf(const QJsonValue &v) { return QDateTime::fromString(v.toString(), Qt::ISODateWithMs); }
QString line(const QJsonValue &v) { return spelled(v.toString().simplified()); }

/// Seconds since 1970, or 0. A span has a hundred thousand of them, so the usual form is read by hand.
double secondsOf(const QJsonValue &v)
{
    const QString s = v.toString();
    if (s.size() == 20 && s.at(10) == 'T' && s.at(19) == 'Z') {
        const QStringView t(s);
        const QDate day(t.mid(0, 4).toInt(), t.mid(5, 2).toInt(), t.mid(8, 2).toInt());
        static const qint64 epoch = QDate(1970, 1, 1).toJulianDay();
        if (day.isValid())
            return double((day.toJulianDay() - epoch) * 86400 + t.mid(11, 2).toInt() * 3600 + t.mid(14, 2).toInt() * 60 + t.mid(17, 2).toInt());
    }
    const QDateTime time = timeOf(v);
    return time.isValid() ? time.toMSecsSinceEpoch() / 1000.0 : 0;
}

QString lasted(qint64 seconds)
{
    const qint64 minutes = seconds / 60;
    if (seconds > 0 && minutes == 0) return QStringLiteral("under 1 min");
    if (minutes < 60) return QStringLiteral("%1 min").arg(minutes);
    return QStringLiteral("%1 h %2 min").arg(minutes / 60).arg(minutes % 60);
}

/// Local time, with the day when the span is more than one.
QString when(const QDateTime &at, qint64 span)
{
    return QLocale(QLocale::English).toString(at.toLocalTime(), span > 36 * 3600 ? QStringLiteral("d MMM HH:mm") : QStringLiteral("HH:mm"));
}

QString kindWord(const QString &kind, const QString &reason)
{
    if (kind == "waited") {
        if (reason == "question") return QStringLiteral("waited for you: a question");
        if (reason == "terminal") return QStringLiteral("waited for you: it asked in its terminal");
        if (reason == "interrupted") return QStringLiteral("waited for you: interrupted");
        return reason.isEmpty() ? QStringLiteral("waited for you") : "waited for you: " + reason;
    }
    if (kind == "your_turn") return QStringLiteral("your turn: it finished");
    if (kind == "review") return QStringLiteral("in review");
    if (kind == "limit") return QStringLiteral("stopped by a limit");
    if (kind == "mixed") return QStringLiteral("several states, too short to draw apart");
    return kind; // worked, failed, ended, and what a newer Core says
}

QString markWord(const QString &kind)
{
    if (kind == "pull_opened") return QStringLiteral("pull request opened");
    if (kind == "checks_failed") return QStringLiteral("checks failed");
    return kind;
}
}

TimelineController::TimelineController(RpcFunction rpc, PlanController::SessionLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)), m_lanes(this)
{
    m_now = [] { return QDateTime::currentDateTimeUtc(); };
    m_poll.setInterval(30000);
    connect(&m_poll, &QTimer::timeout, this, &TimelineController::read);
    m_release.setSingleShot(true);
    m_release.setInterval(4000);
    connect(&m_release, &QTimer::timeout, this, [this] { hold(false); });
}

void TimelineController::setSupported(bool on)
{
    m_supported = on;
    if (!on) {
        m_first = ++m_asked;
        m_answer = {};
        m_drawn.clear();
        rebuild();
    } else if (m_shown) {
        m_poll.start();
        read();
    }
    emit changed();
}

void TimelineController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    if (shown && m_supported) {
        m_poll.start();
        read();
    } else {
        m_poll.stop();
        m_held = false;
        m_later.reset();
    }
}

void TimelineController::read()
{
    if (!m_supported || !m_shown) return;
    QDateTime from = m_from, to = m_to;
    if (m_span != "custom") {
        const int hours = m_span == "6h" ? 6 : m_span == "7d" ? 7 * 24 : m_span == "30d" ? 30 * 24 : 24;
        to = m_now();
        from = to.addSecs(-hours * 3600);
    }
    const qint64 seconds = std::max<qint64>(1, from.secsTo(to));
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("timeline.get"),
          {{"from", from.toUTC().toString(Qt::ISODate)}, {"to", to.toUTC().toString(Qt::ISODate)},
           {"resolution_seconds", int(std::max<qint64>(1, seconds / std::max(1, m_width)))}},
          [this, asked](const RpcResult &r) {
              // Of another span, or older than what is shown. A slow one is shown while nothing newer came.
              if (asked < m_first || asked <= m_taken) return;
              m_taken = asked;
              if (!r.ok) {
                  m_problem = r.errorMessage;
                  emit changed();
                  return;
              }
              m_problem.clear();
              const QJsonObject answer = r.result.toObject();
              if (m_held && !m_answer.isEmpty()) {
                  m_later = answer;
                  return;
              }
              take(answer);
          });
}

void TimelineController::take(const QJsonObject &answer)
{
    m_answer = answer;
    rebuild();
    emit changed();
}

void TimelineController::hold(bool on)
{
    m_held = on;
    if (on) return m_release.start();
    m_release.stop();
    if (!m_later) return;
    const QJsonObject later = *m_later;
    m_later.reset();
    take(later);
}

void TimelineController::setSpan(const QString &span)
{
    if (span == m_span) return;
    m_span = span;
    m_held = false;
    m_later.reset();
    unpick();
    m_first = m_asked + 1;
    emit changed();
    read();
}

void TimelineController::zoom(double from, double to)
{
    const QDateTime start = timeOf(m_answer.value("from")), end = timeOf(m_answer.value("to"));
    if (!start.isValid() || !end.isValid()) return;
    const double a = std::clamp(std::min(from, to), 0.0, 1.0), b = std::clamp(std::max(from, to), 0.0, 1.0);
    const qint64 all = start.secsTo(end);
    if ((b - a) * all < 60) return;
    m_from = start.addSecs(qint64(a * all));
    m_to = start.addSecs(qint64(b * all));
    m_span.clear(); // so that a second drag reads again
    setSpan(QStringLiteral("custom"));
}

void TimelineController::setWidth(int pixels)
{
    if (pixels > 0) m_width = pixels; // the next reading uses it
}

void TimelineController::setOnlyWaited(bool on)
{
    if (on == m_onlyWaited) return;
    m_onlyWaited = on;
    rebuild();
    emit changed();
}

qint64 TimelineController::spanSeconds() const
{
    return std::max<qint64>(1, timeOf(m_answer.value("from")).secsTo(timeOf(m_answer.value("to"))));
}

QString TimelineController::pieceTip(const QJsonObject &p) const
{
    const QDateTime a = timeOf(p.value("from")), b = timeOf(p.value("to"));
    const qint64 all = spanSeconds();
    const QString step = line(p.value("step"));
    return when(a, all) + " to " + when(b, all) + " (" + lasted(a.secsTo(b)) + "): "
           + kindWord(p.value("kind").toString(), line(p.value("reason"))) + (step.isEmpty() ? QString() : "\nStep: " + step);
}

QString TimelineController::markTip(const QJsonObject &mark) const
{
    const QString kind = mark.value("kind").toString(), text = line(mark.value("text"));
    const int count = mark.value("count").toInt(); // marks too close to draw apart are one
    return when(timeOf(mark.value("at")), spanSeconds()) + " " + markWord(kind) + (text.isEmpty() ? QString() : ": " + text)
           + (count > 1 ? QStringLiteral(" (%1 in all)").arg(count) : QString());
}

void TimelineController::rebuild()
{
    const QDateTime from = timeOf(m_answer.value("from")), to = timeOf(m_answer.value("to"));
    const qint64 all = std::max<qint64>(1, from.secsTo(to));
    const auto place = [&](const QDateTime &t) { return std::clamp(double(from.secsTo(t)) / double(all), 0.0, 1.0); };
    const double start = secondsOf(m_answer.value("from")), end = secondsOf(m_answer.value("to"));
    struct Lane {
        QString project;
        double first;
        PlanRows::Row row;
    };
    QList<Lane> lanes;
    m_lane.clear();
    for (const auto &value : m_answer.value("lanes").toArray()) {
        const QJsonObject lane = value.toObject();
        const QString id = lane.value("session_id").toString();
        m_lane.insert(id, lane);
        if (m_onlyWaited && lane.value("waited_seconds").toInteger() <= 0) continue;
        Drawn &drawn = m_drawn[id];
        const QJsonArray given = lane.value("pieces").toArray(), marked = lane.value("marks").toArray();
        if (!drawn.piecesValue.isValid() || drawn.pieces != given || drawn.marks != marked) {
            QList<LanePiece> pieces;
            QList<LaneMark> marks;
            drawn.first = 0;
            for (int i = 0; i < given.size(); ++i) {
                const QJsonObject p = given.at(i).toObject();
                const double a = secondsOf(p.value("from")), b = secondsOf(p.value("to"));
                if (!a || !(a < b) || b <= start || a >= end) continue; // a clock set back, or outside the span
                if (!drawn.first || a < drawn.first) drawn.first = a;
                pieces << LanePiece{a, b, p.value("kind").toString(), i};
            }
            for (int i = 0; i < marked.size(); ++i) {
                const QJsonObject mark = marked.at(i).toObject();
                const double a = secondsOf(mark.value("at")), b = secondsOf(mark.value("end"));
                if (a > end || (b ? b : a) < start) continue;
                marks << LaneMark{a, b, mark.value("kind").toString(), i};
            }
            drawn.pieces = given;
            drawn.marks = marked;
            drawn.piecesValue = QVariant::fromValue(pieces);
            drawn.marksValue = QVariant::fromValue(marks);
        }
        if (!drawn.first) continue;
        const auto s = m_session(id);
        QString name = line(lane.value("name"));
        if (name.isEmpty()) name = s ? spelled(s->name.simplified()) : QStringLiteral("Not available");
        const QString project = lane.value("project").toString(), host = line(lane.value("host"));
        QStringList under;
        if (!project.isEmpty()) under << line(lane.value("project")); // the name of the repository
        if (!host.isEmpty()) under << "on " + host;
        if (lane.value("removed").toBool()) under << QStringLiteral("removed");
        const qint64 waited = lane.value("waited_seconds").toInteger();
        lanes << Lane{project, drawn.first,
                      {id, {{"session", id}, {"name", name}, {"under", under.join(QStringLiteral(" \u00b7 "))},
                            {"removed", lane.value("removed").toBool()}, {"openable", s.has_value()}, {"pieces", drawn.piecesValue}, {"marks", drawn.marksValue},
                            {"worked", "worked " + lasted(lane.value("worked_seconds").toInteger())},
                            {"waited", "waited for you " + lasted(waited)}, {"waitedAny", waited > 0},
                            {"yours", "your turn " + lasted(lane.value("your_turn_seconds").toInteger())}}}};
    }
    std::stable_sort(lanes.begin(), lanes.end(), [](const Lane &a, const Lane &b) {
        return a.project != b.project ? a.project < b.project : a.first < b.first;
    });
    QList<PlanRows::Row> rows;
    for (const Lane &lane : std::as_const(lanes)) rows << lane.row;
    m_lanes.set(rows);

    m_axis.clear();
    m_sentence.clear();
    if (m_answer.isEmpty()) return;
    QVariantList gaps, atOnce, ticks;
    for (const auto &value : m_answer.value("gaps").toArray()) {
        const QJsonObject gap = value.toObject();
        const double a = place(timeOf(gap.value("from"))), b = place(timeOf(gap.value("to")));
        if (b > a) gaps << QVariantMap{{"x", a}, {"width", b - a}};
    }
    const QJsonArray counts = m_answer.value("at_once").toArray();
    int most = 1;
    for (int i = 0; i < counts.size(); ++i) {
        const QJsonObject c = counts.at(i).toObject();
        const double a = place(timeOf(c.value("at")));
        const double b = i + 1 < counts.size() ? place(timeOf(counts.at(i + 1).toObject().value("at"))) : 1.0;
        const int working = c.value("working").toInt(), waiting = c.value("waiting").toInt();
        most = std::max(most, working + waiting);
        if (b > a && working + waiting > 0) atOnce << QVariantMap{{"x", a}, {"width", b - a}, {"working", working}, {"waiting", waiting}};
    }
    for (int i = 0; i <= 4; ++i) ticks << QVariantMap{{"x", i / 4.0}, {"text", i == 4 && m_span != "custom" ? QStringLiteral("now") : when(from.addSecs(all * i / 4), all)}};
    m_axis = {{"gaps", gaps}, {"atOnce", atOnce}, {"most", most}, {"ticks", ticks}, {"from", start}, {"to", end}};

    const QJsonObject waited = m_answer.value("waited").toObject(), longest = waited.value("longest").toObject();
    const qint64 total = waited.value("seconds").toInteger();
    if (total <= 0) {
        m_sentence = QStringLiteral("No agent waited for you in this span.");
        return;
    }
    m_sentence = "Agents waited for you " + lasted(total) + " in this span";
    if (!longest.isEmpty()) {
        const QString id = longest.value("session_id").toString();
        QString name;
        for (const auto &value : m_answer.value("lanes").toArray())
            if (value.toObject().value("session_id").toString() == id) name = line(value.toObject().value("name"));
        if (name.isEmpty()) name = QStringLiteral("an agent");
        if (name.size() > 40) name = name.left(40) + QChar(0x2026);
        m_sentence += "; the longest was " + lasted(longest.value("seconds").toInteger()) + " (" + name + ", " + when(timeOf(longest.value("from")), all) + ")";
    }
    m_sentence += '.';
}

QString TimelineController::sentenceTip() const
{
    const qint64 added = m_answer.value("waited").toObject().value("added_seconds").toInteger();
    return added > 0 ? "Added up over the agents: " + lasted(added) : QString();
}

QString TimelineController::since() const
{
    const auto day = [](const QDateTime &t) { return QLocale(QLocale::English).toString(t.toLocalTime(), QStringLiteral("d MMMM yyyy")); };
    QStringList out;
    const QDateTime states = timeOf(m_answer.value("states_since")), details = timeOf(m_answer.value("details_since"));
    if (states.isValid()) out << "Recorded since " + day(states) + '.';
    else if (loaded()) out << QStringLiteral("Nothing is recorded yet.");
    if (details.isValid()) out << "Details since " + day(details) + '.';
    return out.join(' ');
}

QStringList TimelineController::notes() const
{
    QStringList out;
    for (const auto &note : m_answer.value("notes").toArray()) out << line(note);
    const int more = m_answer.value("more_lanes").toInt();
    if (more > 0) out << QStringLiteral("%1 more agents are not shown; the busiest are.").arg(more);
    return out;
}

QVariantList TimelineController::piecesOf(const QString &session) const
{
    const int row = m_lanes.rowOf(session);
    if (row < 0) return {};
    const QJsonArray given = m_lane.value(session).value("pieces").toArray();
    const double start = m_axis.value("from").toDouble(), length = std::max(1.0, m_axis.value("to").toDouble() - start);
    QVariantList out;
    for (const LanePiece &p : m_lanes.at(row).value("pieces").value<QList<LanePiece>>()) {
        const double a = std::clamp((p.from - start) / length, 0.0, 1.0), b = std::clamp((p.to - start) / length, 0.0, 1.0);
        out << QVariantMap{{"index", p.index}, {"kind", p.kind}, {"x", a}, {"width", b - a}, {"tip", pieceTip(given.at(p.index).toObject())}};
    }
    return out;
}

QVariantList TimelineController::marksOf(const QString &session) const
{
    const int row = m_lanes.rowOf(session);
    if (row < 0) return {};
    const QJsonArray given = m_lane.value(session).value("marks").toArray();
    const double start = m_axis.value("from").toDouble(), length = std::max(1.0, m_axis.value("to").toDouble() - start);
    QVariantList out;
    for (const LaneMark &m : m_lanes.at(row).value("marks").value<QList<LaneMark>>()) {
        const double a = std::clamp((m.at - start) / length, 0.0, 1.0), b = m.end ? std::clamp((m.end - start) / length, 0.0, 1.0) : a;
        out << QVariantMap{{"kind", m.kind}, {"x", a}, {"width", b - a}, {"tip", markTip(given.at(m.index).toObject())}};
    }
    return out;
}

QVariantMap TimelineController::at(const QString &session, double x, double y, double pixel) const
{
    QVariantMap nothing{{"tip", QString()}, {"index", -1}};
    const int row = m_lanes.rowOf(session);
    if (row < 0 || x < 0 || x > 1) return nothing;
    const double start = m_axis.value("from").toDouble(), length = std::max(1.0, m_axis.value("to").toDouble() - start);
    const double time = start + x * length, near = 3 * pixel * length;
    // The marks: moments above the pieces, subagents under them.
    const bool top = y < 0.2, bottom = y > 0.7;
    if (top || bottom) {
        for (const LaneMark &m : m_lanes.at(row).value("marks").value<QList<LaneMark>>()) {
            if (bottom != (m.kind == QLatin1String("subagent"))) continue;
            if (time < m.at - near || time > (m.end ? m.end : m.at) + near) continue;
            return {{"tip", markTip(m_lane.value(session).value("marks").toArray().at(m.index).toObject())}, {"index", -1}};
        }
        return nothing;
    }
    for (const auto &value : m_axis.value("gaps").toList()) {
        const QVariantMap gap = value.toMap();
        if (x >= gap.value("x").toDouble() && x <= gap.value("x").toDouble() + gap.value("width").toDouble())
            return {{"tip", QStringLiteral("Not recorded: Core did not run")}, {"index", -1}};
    }
    // A wait is drawn over its neighbours and at least a pixel wide, so it is found first.
    const auto pieces = m_lanes.at(row).value("pieces").value<QList<LanePiece>>();
    const LanePiece *found = nullptr;
    for (const LanePiece &p : pieces) {
        const bool asks = p.kind == QLatin1String("waited");
        if (time < p.from || time > std::max(p.to, asks ? p.from + pixel * length : p.to)) continue;
        found = &p;
        if (asks) break;
    }
    if (!found) return nothing;
    return {{"tip", pieceTip(m_lane.value(session).value("pieces").toArray().at(found->index).toObject())}, {"index", found->index}};
}

void TimelineController::pick(const QString &session, int piece)
{
    const int row = m_lanes.rowOf(session);
    const QJsonArray given = m_lane.value(session).value("pieces").toArray();
    if (row < 0 || piece < 0 || piece >= given.size()) return;
    const QVariantMap lane = m_lanes.at(row);
    m_picked = {{"session", session}, {"title", lane.value("name")}, {"text", pieceTip(given.at(piece).toObject())}, {"open", lane.value("openable")}};
    emit pickedChanged();
}

void TimelineController::unpick()
{
    if (m_picked.isEmpty()) return;
    m_picked.clear();
    emit pickedChanged();
}

void TimelineController::open(const QString &session)
{
    if (m_session(session)) emit agentRequested(session);
}

} // namespace sy
