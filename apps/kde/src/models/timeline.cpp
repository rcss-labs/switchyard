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

/// Local time, with the day where the axis has more than one.
QString when(const QDateTime &at, bool dated)
{
    return QLocale(QLocale::English).toString(at.toLocalTime(), dated ? QStringLiteral("d MMM HH:mm") : QStringLiteral("HH:mm"));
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

const QString shortLane = QStringLiteral("short");
/// The pixels a break has on the axis.
constexpr double breakPixels = 36;

/// "10 h", "3 d", "40 min": for the narrow place of a break.
QString roughly(double seconds)
{
    if (seconds < 3600) return QStringLiteral("%1 min").arg(qRound(seconds / 60));
    if (seconds < 48 * 3600) return QStringLiteral("%1 h").arg(qRound(seconds / 3600));
    return QStringLiteral("%1 d").arg(qRound(seconds / 86400));
}

QString breakTip(double from, double to)
{
    const auto at = [](double s) { return when(QDateTime::fromMSecsSinceEpoch(qint64(s * 1000)), true); };
    return "Nothing to show from " + at(from) + " to " + at(to) + " (" + lasted(qint64(to - from)) + ")";
}

QString markWord(const QString &kind)
{
    if (kind == "pull_opened") return QStringLiteral("pull request opened");
    if (kind == "checks_failed") return QStringLiteral("checks failed");
    return kind;
}
}

TimeAxis::TimeAxis(double a, double b, const QList<QPair<double, double>> &given, double each) : from(a), to(b)
{
    double kept = std::max(1.0, to - from), last = from;
    for (const auto &[start, end] : given) {
        const double s = std::max(start, last), e = std::min(end, to);
        if (!(s < e)) continue;
        breaks << Break{s, e, 0, 0};
        kept -= e - s;
        last = e;
    }
    if (kept <= 0) { // nothing but breaks: then there is nothing to give room to
        breaks.clear();
        kept = std::max(1.0, to - from);
    }
    const double wide = breaks.isEmpty() ? 0 : std::min(each, 0.33 / double(breaks.size()));
    scale = (1 - wide * double(breaks.size())) / kept;
    double folded = 0;
    for (int i = 0; i < breaks.size(); ++i) {
        Break &one = breaks[i];
        one.x = (one.from - from - folded) * scale + i * wide;
        one.width = wide;
        folded += one.to - one.from;
    }
}

double TimeAxis::place(double time) const
{
    double at = (time - from) * scale;
    for (const Break &one : breaks) {
        if (time <= one.from) break;
        if (time < one.to) return one.x + (time - one.from) / (one.to - one.from) * one.width;
        at += one.width - (one.to - one.from) * scale;
    }
    return std::clamp(at, 0.0, 1.0);
}

double TimeAxis::time(double place) const
{
    double start = from, x = 0;
    for (const Break &one : breaks) {
        if (place < one.x) break;
        if (place <= one.x + one.width) return one.from + (place - one.x) / one.width * (one.to - one.from);
        start = one.to;
        x = one.x + one.width;
    }
    return std::clamp(start + (place - x) / std::max(1e-12, scale), from, to);
}

const TimeAxis::Break *TimeAxis::breakAt(double place) const
{
    for (const Break &one : breaks)
        if (place >= one.x && place <= one.x + one.width) return &one;
    return nullptr;
}

TimelineController::TimelineController(RpcFunction rpc, PlanController::SessionLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)), m_lanes(this)
{
    m_now = [] { return QDateTime::currentDateTimeUtc(); };
    m_poll.setInterval(30000);
    connect(&m_poll, &QTimer::timeout, this, &TimelineController::read);
    m_resized.setSingleShot(true);
    m_resized.setInterval(250);
    connect(&m_resized, &QTimer::timeout, this, &TimelineController::read);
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
    m_readWidth = m_width;
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("timeline.get"),
          {{"from", from.toUTC().toString(Qt::ISODate)}, {"to", to.toUTC().toString(Qt::ISODate)},
           {"fit", true}, {"resolution_seconds", int(std::max<qint64>(1, seconds / std::max(1, m_width)))}},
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
    if (!(m_time.from < m_time.to)) return;
    const auto a = qint64(m_time.time(std::clamp(std::min(from, to), 0.0, 1.0)));
    const auto b = qint64(m_time.time(std::clamp(std::max(from, to), 0.0, 1.0)));
    if (b - a < 60) return;
    m_from = QDateTime::fromSecsSinceEpoch(a, QTimeZone::UTC);
    m_to = QDateTime::fromSecsSinceEpoch(b, QTimeZone::UTC);
    m_span.clear(); // so that a second drag reads again
    setSpan(QStringLiteral("custom"));
}

void TimelineController::setWidth(int pixels, double letters)
{
    if (pixels <= 0 || (pixels == m_width && letters == m_letters)) return;
    m_width = pixels;
    m_letters = letters;
    if (!m_answer.isEmpty()) {
        rebuildAxis();
        emit changed();
    }
    // What was joined for another width is too coarse or too fine for this one.
    if (m_readWidth && std::abs(m_width - m_readWidth) * 10 > m_readWidth) m_resized.start();
}

void TimelineController::toggleShort()
{
    m_shortOpen = !m_shortOpen;
    rebuild();
    emit changed();
}

void TimelineController::setOnlyWaited(bool on)
{
    if (on == m_onlyWaited) return;
    m_onlyWaited = on;
    rebuild();
    emit changed();
}

bool TimelineController::dated() const
{
    return timeOf(m_answer.value("from")).toLocalTime().date() != timeOf(m_answer.value("to")).toLocalTime().date();
}

QString TimelineController::pieceTip(const QJsonObject &p) const
{
    const QDateTime a = timeOf(p.value("from")), b = timeOf(p.value("to"));
    const bool day = dated();
    const QString step = line(p.value("step"));
    const QString of = line(p.value("of")); // in the line of several agents
    return (of.isEmpty() ? QString() : of + ": ") + when(a, day) + " to " + when(b, day) + " (" + lasted(a.secsTo(b)) + "): "
           + kindWord(p.value("kind").toString(), line(p.value("reason"))) + (step.isEmpty() ? QString() : "\nStep: " + step);
}

QString TimelineController::markTip(const QJsonObject &mark) const
{
    const QString kind = mark.value("kind").toString(), text = line(mark.value("text"));
    const int count = mark.value("count").toInt(); // marks too close to draw apart are one
    return when(timeOf(mark.value("at")), dated()) + " " + markWord(kind) + (text.isEmpty() ? QString() : ": " + text)
           + (count > 1 ? QStringLiteral(" (%1 in all)").arg(count) : QString());
}

void TimelineController::rebuildAxis()
{
    m_axis.clear();
    m_time = {};
    if (m_answer.isEmpty()) return;
    QList<QPair<double, double>> breaks;
    for (const auto &value : m_answer.value("breaks").toArray())
        breaks << qMakePair(secondsOf(value.toObject().value("from")), secondsOf(value.toObject().value("to")));
    m_time = TimeAxis(secondsOf(m_answer.value("from")), secondsOf(m_answer.value("to")), breaks, breakPixels * m_letters / m_width);
    QVariantList gaps, atOnce;
    for (const auto &value : m_answer.value("gaps").toArray()) {
        const QJsonObject gap = value.toObject();
        const double a = m_time.place(secondsOf(gap.value("from"))), b = m_time.place(secondsOf(gap.value("to")));
        // Beside a break the hatching would only say again that there is nothing.
        const bool folded = std::any_of(m_time.breaks.cbegin(), m_time.breaks.cend(), [&](const TimeAxis::Break &one) { return a < one.x + one.width && b > one.x; });
        if (b > a && !folded) gaps << QVariantMap{{"x", a}, {"width", b - a}};
    }
    const QJsonArray counts = m_answer.value("at_once").toArray();
    int most = 1;
    for (int i = 0; i < counts.size(); ++i) {
        const QJsonObject c = counts.at(i).toObject();
        const double a = m_time.place(secondsOf(c.value("at")));
        const double b = i + 1 < counts.size() ? m_time.place(secondsOf(counts.at(i + 1).toObject().value("at"))) : 1.0;
        const int working = c.value("working").toInt(), waiting = c.value("waiting").toInt();
        most = std::max(most, working + waiting);
        if (b > a && working + waiting > 0) atOnce << QVariantMap{{"x", a}, {"width", b - a}, {"working", working}, {"waiting", waiting}};
    }
    m_axis = {{"time", QVariant::fromValue(m_time)}, {"gaps", gaps}, {"atOnce", atOnce}, {"most", most}, {"ticks", ticks()}};
}

// Round local times that fit beside each other, the length of every break, and "now".
QVariantList TimelineController::ticks() const
{
    struct Label {
        double left, right;
        QVariantMap tick;
    };
    QList<Label> labels;
    const double letter = 7 * m_letters, apart = 12 * m_letters;
    const auto put = [&](double x, const QString &text, const QString &tip = {}) {
        const double wide = letter * double(text.size());
        const double left = std::clamp(x * m_width - wide / 2, 0.0, std::max(0.0, m_width - wide));
        for (const Label &other : std::as_const(labels))
            if (left < other.right + apart && left + wide + apart > other.left) return false;
        labels << Label{left, left + wide, {{"x", x}, {"text", text}, {"tip", tip}}};
        return true;
    };
    const auto local = [](double seconds) { return QDateTime::fromMSecsSinceEpoch(qint64(seconds * 1000)); };
    const QLocale english(QLocale::English);
    if (m_span != "custom") put(1, QStringLiteral("now"));
    for (const TimeAxis::Break &one : m_time.breaks)
        for (const char *words : {"%1 not shown", "%1"})
            if (put(one.x + one.width / 2, QString::fromLatin1(words).arg(roughly(one.to - one.from)), breakTip(one.from, one.to))) break;
    const double pixels = m_time.scale * m_width; // of a second
    const QDate first = local(m_time.from).date(), last = local(m_time.to).date();
    const auto wanted = [&](int step) {
        return step * pixels >= letter * (step >= 86400 ? 6 : 5) + 2.5 * apart;
    };
    static constexpr int steps[] = {60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 2 * 86400, 7 * 86400};
    int step = steps[std::size(steps) - 1];
    for (const int one : steps)
        if (wanted(one)) {
            step = one;
            break;
        }
    QDate named; // the day that the last label with a day says
    for (QDate day = first; day <= last; day = day.addDays(1)) {
        if (step >= 86400 && day.toJulianDay() % (step / 86400)) continue;
        for (int second = 0; second < 86400; second += step) {
            const QDateTime at(day, QTime(0, 0).addSecs(second));
            const double time = double(at.toSecsSinceEpoch()), x = m_time.place(time);
            if (time < m_time.from || time > m_time.to || m_time.breakAt(x)) continue;
            if (step >= 86400) {
                put(x, english.toString(at, QStringLiteral("d MMM")));
            } else if (first != last && named != day && put(x, english.toString(at, QStringLiteral("d MMM HH:mm")))) {
                named = day;
            } else if (first == last || named == day || day == first) {
                put(x, english.toString(at, QStringLiteral("HH:mm")));
            }
        }
    }
    std::sort(labels.begin(), labels.end(), [](const Label &a, const Label &b) { return a.left < b.left; });
    QVariantList out;
    for (const Label &label : std::as_const(labels)) out << label.tick;
    return out;
}

/// The agents that Core calls short as one lane, when there are several.
static QJsonObject shortOnes(const QJsonArray &lanes)
{
    QList<QJsonObject> pieces;
    qint64 worked = 0, yours = 0;
    int count = 0;
    for (const auto &value : lanes) {
        const QJsonObject lane = value.toObject();
        if (!lane.value("short").toBool()) continue;
        ++count;
        worked += lane.value("worked_seconds").toInteger();
        yours += lane.value("your_turn_seconds").toInteger();
        for (const auto &part : lane.value("pieces").toArray()) {
            QJsonObject piece = part.toObject();
            piece.insert("of", lane.value("name").toString("Not available"));
            pieces << piece;
        }
    }
    if (count < 2) return {};
    std::stable_sort(pieces.begin(), pieces.end(), [](const QJsonObject &a, const QJsonObject &b) { return secondsOf(a.value("from")) < secondsOf(b.value("from")); });
    QJsonArray all;
    for (const QJsonObject &piece : std::as_const(pieces)) all << piece;
    return {{"session_id", shortLane}, {"name", QStringLiteral("%1 short agents").arg(count)}, {"removed", true}, {"pieces", all},
            {"worked_seconds", worked}, {"waited_seconds", 0}, {"your_turn_seconds", yours}};
}

void TimelineController::rebuild()
{
    const double start = secondsOf(m_answer.value("from")), end = secondsOf(m_answer.value("to"));
    struct Lane {
        int group; ///< 0 the agents, 1 the line of the short ones, 2 those one by one
        QString project;
        double first;
        PlanRows::Row row;
    };
    QList<Lane> lanes;
    m_lane.clear();
    QJsonArray given = m_answer.value("lanes").toArray();
    const QJsonObject folded = shortOnes(given);
    if (!folded.isEmpty()) given << folded;
    for (const auto &value : std::as_const(given)) {
        const QJsonObject lane = value.toObject();
        const QString id = lane.value("session_id").toString();
        const bool one = id == shortLane, tiny = !folded.isEmpty() && lane.value("short").toBool();
        m_lane.insert(id, lane);
        if (tiny && !m_shortOpen) continue;
        if (m_onlyWaited && lane.value("waited_seconds").toInteger() <= 0) continue;
        Drawn &drawn = m_drawn[id];
        const QJsonArray parts = lane.value("pieces").toArray(), marked = lane.value("marks").toArray();
        if (!drawn.piecesValue.isValid() || drawn.pieces != parts || drawn.marks != marked) {
            QList<LanePiece> pieces;
            QList<LaneMark> marks;
            drawn.first = 0;
            for (int i = 0; i < parts.size(); ++i) {
                const QJsonObject p = parts.at(i).toObject();
                const double a = secondsOf(p.value("from")), b = secondsOf(p.value("to"));
                if (!a || !(a < b) || b <= start || a >= end) continue; // a clock set back, or outside the span
                if (!drawn.first || a < drawn.first) drawn.first = a;
                pieces << LanePiece{a, b, p.value("kind").toString(), i};
            }
            for (int i = 0; i < marked.size(); ++i) {
                const QJsonObject mark = marked.at(i).toObject();
                const double a = secondsOf(mark.value("at")), b = secondsOf(mark.value("end"));
                if (a > end || (b ? b : a) < start) continue;
                marks << LaneMark{a, b, mark.value("kind").toString(), i, std::max(1, mark.value("count").toInt())};
            }
            drawn.pieces = parts;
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
        if (lane.value("removed").toBool() && !one) under << QStringLiteral("removed");
        const qint64 waited = lane.value("waited_seconds").toInteger();
        const qint64 worked = lane.value("worked_seconds").toInteger(), yours = lane.value("your_turn_seconds").toInteger();
        lanes << Lane{one ? 1 : tiny ? 2 : 0, project, drawn.first,
                      {id, {{"session", id}, {"name", name}, {"under", under.join(QStringLiteral(" \u00b7 "))},
                            {"removed", lane.value("removed").toBool()}, {"openable", s.has_value()}, {"pieces", drawn.piecesValue}, {"marks", drawn.marksValue},
                            {"worked", "worked " + lasted(worked)}, {"workedAny", worked > 0},
                            {"waited", "waited for you " + lasted(waited)}, {"waitedAny", waited > 0},
                            {"yours", "your turn " + lasted(yours)}, {"yoursAny", yours > 0},
                            {"folds", one}, {"open", one && m_shortOpen}}}};
    }
    std::stable_sort(lanes.begin(), lanes.end(), [](const Lane &a, const Lane &b) {
        if (a.group != b.group) return a.group < b.group;
        if (a.project.isEmpty() != b.project.isEmpty()) return b.project.isEmpty();
        return a.project != b.project ? a.project < b.project : a.first < b.first;
    });
    QList<PlanRows::Row> rows;
    for (const Lane &lane : std::as_const(lanes)) rows << lane.row;
    m_lanes.set(rows);

    rebuildAxis();
    m_sentence.clear();
    if (m_answer.isEmpty()) return;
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
        m_sentence += "; the longest was " + lasted(longest.value("seconds").toInteger()) + " (" + name + ", " + when(timeOf(longest.value("from")), dated()) + ")";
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
    QVariantList out;
    for (const LanePiece &p : m_lanes.at(row).value("pieces").value<QList<LanePiece>>()) {
        const double a = m_time.place(p.from), b = m_time.place(p.to);
        out << QVariantMap{{"index", p.index}, {"kind", p.kind}, {"x", a}, {"width", b - a}, {"tip", pieceTip(given.at(p.index).toObject())}};
    }
    return out;
}

QVariantList TimelineController::marksOf(const QString &session) const
{
    const int row = m_lanes.rowOf(session);
    if (row < 0) return {};
    const QJsonArray given = m_lane.value(session).value("marks").toArray();
    QVariantList out;
    for (const LaneMark &m : m_lanes.at(row).value("marks").value<QList<LaneMark>>()) {
        const double a = m_time.place(m.at), b = m.end ? m_time.place(m.end) : a;
        out << QVariantMap{{"kind", m.kind}, {"x", a}, {"width", b - a}, {"tip", markTip(given.at(m.index).toObject())}};
    }
    return out;
}

QVariantMap TimelineController::at(const QString &session, double x, double y, double pixel) const
{
    QVariantMap nothing{{"tip", QString()}, {"index", -1}};
    const int row = m_lanes.rowOf(session);
    if (row < 0 || x < 0 || x > 1) return nothing;
    if (const TimeAxis::Break *one = m_time.breakAt(x)) return {{"tip", breakTip(one->from, one->to)}, {"index", -1}};
    const double time = m_time.time(x), second = pixel / std::max(1e-12, m_time.scale); // the seconds of a pixel
    // The marks: moments above the pieces, subagents under them.
    const bool top = y < 0.3, bottom = y > 0.86;
    if (top || bottom) {
        for (const LaneMark &m : m_lanes.at(row).value("marks").value<QList<LaneMark>>()) {
            if (bottom != (m.kind == QLatin1String("subagent"))) continue;
            // A number has more room than the diamond of one.
            const double near = (m.count > 1 && !bottom ? 9 : 4) * second;
            if (time < m.at - near || time > (m.end && bottom ? m.end : m.at) + near) continue;
            return {{"tip", markTip(m_lane.value(session).value("marks").toArray().at(m.index).toObject())}, {"index", -1}};
        }
        return nothing;
    }
    for (const auto &value : m_axis.value("gaps").toList()) {
        const QVariantMap gap = value.toMap();
        if (x >= gap.value("x").toDouble() && x <= gap.value("x").toDouble() + gap.value("width").toDouble())
            return {{"tip", QStringLiteral("Not recorded: Core did not run")}, {"index", -1}};
    }
    // A wait is drawn over its neighbours and is never narrower than 3 pixels, so it is found first.
    const auto pieces = m_lanes.at(row).value("pieces").value<QList<LanePiece>>();
    const LanePiece *found = nullptr;
    for (const LanePiece &p : pieces) {
        const bool asks = p.kind == QLatin1String("waited");
        if (time < p.from || time > std::max(p.to, asks ? p.from + 3 * second : p.to)) continue;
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
