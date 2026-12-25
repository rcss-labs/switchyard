#include "models/timeline.h"

#include <QJsonArray>
#include <QLocale>
#include <QSet>
#include <QTimeZone>
#include <algorithm>
#include <cmath>
#include <optional>
#include <utility>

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
    if (minutes % 60 == 0) return QStringLiteral("%1 h").arg(minutes / 60);
    return QStringLiteral("%1 h %2 min").arg(minutes / 60).arg(minutes % 60);
}

/// Local time, with the day where the axis has more than one.
QString when(double seconds, bool dated)
{
    return QLocale(QLocale::English).toString(QDateTime::fromMSecsSinceEpoch(qint64(seconds * 1000)), dated ? QStringLiteral("d MMM HH:mm") : QStringLiteral("HH:mm"));
}

QString kindWord(const QString &kind, const QString &reason)
{
    if (kind == "waited") {
        if (reason == "question") return QStringLiteral("waited for you: a question");
        if (reason == "terminal") return QStringLiteral("waited for you: it asked in its terminal");
        if (reason == "interrupted") return QStringLiteral("waited for you: interrupted");
        return reason.isEmpty() ? QStringLiteral("waited for you") : "waited for you: " + reason;
    }
    if (kind == "your_turn") return QStringLiteral("finished, idle");
    if (kind == "review") return QStringLiteral("in review");
    if (kind == "limit") return QStringLiteral("at a limit");
    return kind; // worked, failed, and what a newer Core says
}

QString markWord(const QString &kind)
{
    if (kind == "question") return QStringLiteral("asked");
    if (kind == "pull_opened") return QStringLiteral("pull request opened");
    if (kind == "checks_failed") return QStringLiteral("checks failed");
    if (kind == "circles") return QStringLiteral("went in circles");
    if (kind == "step") return QStringLiteral("step finished");
    return kind; // merged, tag, and what a newer Core says
}

/// The pixels a break has on the axis.
constexpr double breakPixels = 28;
/// The least time of an agent that has a row of its own when it is removed.
constexpr double shortSeconds = 60;
constexpr int eventsTold = 4;

/// "19 h", "3 d", "40 min": of a break.
QString roughly(double seconds)
{
    if (seconds < 3600) return QStringLiteral("%1 min").arg(qRound(seconds / 60));
    if (seconds < 72 * 3600) return QStringLiteral("%1 h").arg(qRound(seconds / 3600));
    return QStringLiteral("%1 d").arg(qRound(seconds / 86400));
}

/// The round local time before `at`, as Core begins a fitted answer: an older Core does not.
double roundBefore(double at, double axis)
{
    const int step = axis < 3600 ? 300 : axis < 12 * 3600 ? 900 : axis < 72 * 3600 ? 3600 : 6 * 3600;
    const int offset = QDateTime::fromSecsSinceEpoch(qint64(at)).offsetFromUtc();
    return std::floor((at + offset) / step) * step - offset;
}
}

QList<LanePiece> barOf(const QList<LanePiece> &pieces, const TimeAxis &axis, double width)
{
    if (axis.fitted) return pieces;
    constexpr double narrow = 7 - 1e-6, near = 10 - 1e-6; // of pixels
    const auto asks = [](const LanePiece &p) { return p.kind == QLatin1String("waited"); };
    const auto pixels = [&](double a, double b) { return (axis.place(b) - axis.place(a)) * width; };
    const auto extend = [](LanePiece &last, const LanePiece &p) {
        if (p.to - p.from > last.to - last.from) last.index = p.index;
        last.to = std::max(last.to, p.to);
    };
    // Whether two waits are one: mostly waited for, or no wider than any wait is drawn.
    const auto joins = [&](const LanePiece &a, const LanePiece &b) {
        if (pixels(a.to, b.from) >= near) return false;
        const double waited = a.waited + b.waited;
        return b.to - a.from - waited <= waited || pixels(a.from, b.to) <= narrowestWait + 1e-6;
    };
    const auto join = [&](LanePiece &wait, const LanePiece &p) {
        if (p.from > wait.to) wait.waits += p.waits;
        wait.waited += p.waited;
        extend(wait, p);
    };
    QList<LanePiece> out;
    const auto add = [&](const LanePiece &p) {
        if (out.isEmpty()) return out.append(p);
        LanePiece &last = out.last();
        const double between = pixels(last.to, p.from);
        if (asks(p) && asks(last) && joins(last, p)) return join(last, p);
        if (last.kind == p.kind && !asks(p) && between < narrow) return extend(last, p);
        if (asks(p) && !asks(last) && last.kind != QLatin1String("failed") && out.size() > 1) {
            LanePiece &wait = out[out.size() - 2];
            if (asks(wait) && joins(wait, p)) {
                join(wait, p);
                out.removeLast();
                return;
            }
        }
        if (!asks(p) && !asks(last) && between < narrow) {
            if (pixels(p.from, p.to) < narrow) {
                last.to = p.to;
                return;
            }
            if (pixels(last.from, last.to) < narrow) { // it had only a wait before it
                LanePiece whole = p;
                whole.from = last.from;
                last = whole;
                return;
            }
        }
        out.append(p);
    };
    for (LanePiece p : pieces) {
        if (p.waits == 1) p.waited = p.to - p.from;
        add(p);
    }
    return out;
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
        letGo();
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
          [this, asked, from](const RpcResult &r) {
              // Of another span, or older than what is shown. A slow one is shown while nothing newer came.
              if (asked < m_first || asked <= m_taken) return;
              m_taken = asked;
              const bool held = (m_held || m_dragged) && !m_answer.isEmpty();
              if (!r.ok) {
                  if (held) { // its line would move the lanes
                      m_laterProblem = r.errorMessage;
                      return;
                  }
                  m_problem = r.errorMessage;
                  emit changed();
                  return;
              }
              const QJsonObject answer = r.result.toObject();
              if (held) {
                  m_later = {answer, from};
                  m_laterProblem = QString();
                  return;
              }
              m_problem.clear();
              take(answer, from);
          });
}

void TimelineController::take(const QJsonObject &answer, const QDateTime &from)
{
    m_shownFrom = from;
    m_answer = answer;
    rebuild();
    emit changed();
}

void TimelineController::hold(bool on)
{
    m_held = on;
    if (on) return m_release.start();
    m_release.stop();
    showLater();
}

void TimelineController::drag(bool on)
{
    m_dragged = on;
    showLater();
}

void TimelineController::showLater()
{
    if (m_held || m_dragged || (!m_later && !m_laterProblem)) return;
    const auto later = std::exchange(m_later, {});
    if (const auto problem = std::exchange(m_laterProblem, {})) m_problem = *problem;
    if (later) take(later->first, later->second);
    else emit changed();
}

void TimelineController::letGo()
{
    m_held = m_dragged = false;
    m_release.stop();
    m_later.reset();
    m_laterProblem.reset();
}

void TimelineController::setSpan(const QString &span)
{
    if (span == m_span) return;
    m_span = span;
    letGo();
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

bool TimelineController::dated() const
{
    return QDateTime::fromSecsSinceEpoch(qint64(m_time.from)).date() != QDateTime::fromSecsSinceEpoch(qint64(m_time.to)).date();
}

void TimelineController::rebuild()
{
    const double start = secondsOf(m_answer.value("from")), end = secondsOf(m_answer.value("to"));
    struct Lane {
        int group; ///< 0 the agents, 1 the removed ones, 2 those of under a minute
        double all;
        PlanRows::Row row;
    };
    QList<Lane> lanes;
    m_lane.clear();
    m_short = 0;
    m_begins = end;
    double earliest = end; // when only short ones are there
    for (const auto &value : m_answer.value("lanes").toArray()) {
        const QJsonObject lane = value.toObject();
        const QString id = lane.value("session_id").toString();
        m_lane.insert(id, lane);
        Drawn &drawn = m_drawn[id];
        const QJsonArray given = lane.value("pieces").toArray();
        if (!drawn.pieces.isValid() || drawn.given != given) {
            QList<LanePiece> pieces;
            drawn.first = drawn.last = drawn.all = 0;
            for (int i = 0; i < given.size(); ++i) {
                const QJsonObject p = given.at(i).toObject();
                const double a = secondsOf(p.value("from")), b = secondsOf(p.value("to"));
                QString kind = p.value("kind").toString();
                // An agent that ended does nothing; a clock may have been set back.
                if (kind == "ended" || !a || !(a < b) || a >= end) continue;
                if (kind == "mixed") kind = QStringLiteral("worked"); // of an older Core, and too short to matter
                if (!drawn.first) drawn.first = a;
                drawn.last = std::max(drawn.last, b);
                drawn.all += b - a;
                pieces << LanePiece{a, b, kind, i, p.value("waits").toInt(1), p.value("waited_seconds").toDouble()};
            }
            drawn.given = given;
            drawn.pieces = QVariant::fromValue(pieces);
        }
        if (!drawn.first) continue;
        const bool removed = lane.value("removed").toBool();
        // An older Core does not say it. One that was there when the span began is cut, not short.
        const bool tiny = lane.value("short").toBool() || (!m_answer.value("fit").toBool() && removed && drawn.first > start && drawn.all < shortSeconds);
        const bool before = drawn.last <= start; // the axis: it has no bar, so its row says when it was
        earliest = std::min(earliest, drawn.first);
        if (tiny) ++m_short;
        else m_begins = std::min(m_begins, drawn.first);
        if (tiny && !m_shortOpen) continue;
        const auto s = m_session(id);
        QString name = line(lane.value("name"));
        if (name.isEmpty()) name = s ? spelled(s->name.simplified()) : QStringLiteral("Not available");
        const QString project = line(lane.value("project")), host = line(lane.value("host"));
        QStringList place;
        if (!project.isEmpty()) place << project;
        if (!host.isEmpty()) place << "on " + host;
        if (removed) place << QStringLiteral("removed");
        const qint64 waited = lane.value("waited_seconds").toInteger(), worked = lane.value("worked_seconds").toInteger(), idle = lane.value("your_turn_seconds").toInteger();
        const QString line = waited > 0 ? "waited for you " + lasted(waited) : tiny || before ? when(drawn.first, true) : QStringLiteral("did not wait");
        lanes << Lane{tiny ? 2 : removed ? 1 : 0, drawn.all,
                      {id, {{"session", id}, {"name", name}, {"place", place.join(QStringLiteral(" \u00b7 "))}, {"removed", removed},
                            {"line", line}, {"waited", waited > 0}, {"pieces", drawn.pieces},
                            {"spoken", name + ": " + (waited > 0 ? "waited for you " + lasted(waited) : QStringLiteral("did not wait")) + ", worked "
                                           + lasted(worked) + ", finished and idle " + lasted(idle)}}}};
    }
    if (m_begins >= end) m_begins = earliest;
    m_begins = std::max(start, roundBefore(m_begins, end - m_begins));
    std::stable_sort(lanes.begin(), lanes.end(), [](const Lane &a, const Lane &b) { return a.group != b.group ? a.group < b.group : a.all > b.all; });
    QList<PlanRows::Row> rows;
    for (const Lane &lane : std::as_const(lanes)) rows << lane.row;
    m_lanes.set(rows);
    rebuildAxis();
}

void TimelineController::rebuildAxis()
{
    m_axis.clear();
    m_time = {};
    if (m_answer.isEmpty()) return;
    QList<QPair<double, double>> given;
    for (const auto &value : m_answer.value("breaks").toArray())
        given << qMakePair(secondsOf(value.toObject().value("from")), secondsOf(value.toObject().value("to")));
    m_time = TimeAxis(m_begins, secondsOf(m_answer.value("to")), given, breakPixels * m_letters / m_width);
    m_time.fitted = m_answer.value("fit").toBool();
    QVariantList breaks;
    for (const TimeAxis::Break &one : m_time.breaks)
        breaks << QVariantMap{{"x", one.x}, {"width", one.width}, {"tip", "Nothing happened for " + roughly(one.to - one.from)}};
    QSet<QString> there;
    for (int row = 0; row < m_lanes.rowCount(); ++row)
        for (const LanePiece &p : drawnOf(m_lanes.at(row).value("session").toString())) there << p.kind;
    QStringList kinds;
    for (const char *kind : {"worked", "waited", "your_turn", "failed", "limit", "review"})
        if (there.contains(QLatin1String(kind))) kinds << QLatin1String(kind);
    m_axis = {{"time", QVariant::fromValue(m_time)}, {"breaks", breaks}, {"ticks", ticks()}, {"kinds", kinds}};
}

// The length of every break, the first time of each stretch between them, "now", and round local times that fit beside those.
QVariantList TimelineController::ticks() const
{
    struct Label {
        double left, right;
        QVariantMap tick;
    };
    QList<Label> labels;
    const double letter = 7 * m_letters, apart = 12 * m_letters;
    const auto widthOf = [&](const QString &text) { return letter * double(text.size()); };
    const auto putAt = [&](double left, const QString &text, const QString &kind) {
        const double wide = widthOf(text);
        left = std::clamp(left, 0.0, std::max(0.0, m_width - wide));
        for (const Label &other : std::as_const(labels))
            if (left < other.right + apart && left + wide + apart > other.left) return false;
        labels << Label{left, left + wide, {{"x", (left + wide / 2) / m_width}, {"text", text}, {"kind", kind}}};
        return true;
    };
    const auto put = [&](double x, const QString &text, const QString &kind) {
        if (!putAt(x * m_width - widthOf(text) / 2, text, kind)) return false;
        labels.last().tick.insert("x", x);
        return true;
    };
    const QLocale english(QLocale::English);
    // A break always says its length. The last one leaves room for "now" as long as it still is over its band.
    const QString now = m_span == "custom" ? QString() : QStringLiteral("now");
    const double room = m_width - (now.isEmpty() ? 0 : widthOf(now) + apart);
    for (const TimeAxis::Break &one : m_time.breaks) {
        const QString text = roughly(one.to - one.from);
        const double wide = widthOf(text), middle = (one.x + one.width / 2) * m_width - wide / 2;
        const double aside = std::min(middle, room - wide);
        const bool over = aside >= 0 && aside + wide >= one.x * m_width;
        if (!over || !putAt(aside, text, QStringLiteral("break"))) putAt(middle, text, QStringLiteral("break"));
    }
    double kept = m_time.to - m_time.from;
    for (const TimeAxis::Break &one : m_time.breaks) kept -= one.to - one.from;
    const double pixels = m_time.scale * m_width; // of a second
    const auto local = [](double time) { return QDateTime::fromSecsSinceEpoch(qint64(time)); };
    const QDate first = local(m_time.from).date(), last = local(m_time.to).date();
    static constexpr int steps[] = {60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 2 * 86400, 7 * 86400};
    const bool days = kept > 72 * 3600;
    int step = steps[std::size(steps) - 1];
    for (const int one : steps)
        if (one * pixels >= 90 * m_letters && (!days || one >= 86400)) {
            step = one;
            break;
        }
    // Each stretch begins with the roundest time that is close to its beginning.
    QList<double> dated; // the times whose labels say their day
    for (qsizetype i = 0; i <= m_time.breaks.size(); ++i) {
        const double begins = i ? m_time.breaks[i - 1].to : m_time.from, ends = i < m_time.breaks.size() ? m_time.breaks[i].from : m_time.to;
        double time = 0;
        for (int size = int(std::size(steps)) - 1; size >= 0 && !time; --size) {
            const int one = steps[size];
            if (one > std::min(step, 86400)) continue;
            const double offset = local(begins).offsetFromUtc(), round = std::ceil((begins + offset) / one) * one - offset;
            if (round < ends && (round - begins) * pixels <= 45 * m_letters) time = round;
        }
        if (!time) time = begins;
        const QDateTime at = local(time);
        QStringList texts;
        if (first == last) texts << english.toString(at, QStringLiteral("HH:mm"));
        else if (step >= 86400 && at.time() == QTime(0, 0)) texts << english.toString(at, QStringLiteral("d MMM"));
        else texts << english.toString(at, QStringLiteral("d MMM HH:mm")) << english.toString(at, QStringLiteral("d MMM"));
        const double x = m_time.place(time);
        for (const QString &text : std::as_const(texts)) {
            // Beside the length of the break it moves aside, but stays at its time.
            const double beside = i ? (m_time.breaks[i - 1].x + m_time.breaks[i - 1].width) * m_width + apart : 0;
            if (!put(x, text, QStringLiteral("time"))) {
                if (!i || beside - x * m_width > 2 * apart || !putAt(std::max(beside, x * m_width - widthOf(text) / 2), text, QStringLiteral("time"))) continue;
                labels.last().tick.insert("line", x);
            }
            if (first != last) dated << time;
            break;
        }
    }
    if (!now.isEmpty()) put(1, now, QStringLiteral("now"));
    const auto named = [&](const QDate &day, double time) {
        return std::any_of(dated.cbegin(), dated.cend(), [&](double one) { return one <= time && local(one).date() == day; });
    };
    for (QDate day = first; day <= last; day = day.addDays(1)) {
        if (step >= 86400 && day.toJulianDay() % (step / 86400)) continue;
        for (int second = 0; second < 86400; second += step) {
            const QDateTime at(day, QTime(0, 0).addSecs(second));
            const double time = double(at.toSecsSinceEpoch()), x = m_time.place(time);
            if (time < m_time.from || time > m_time.to || m_time.breakAt(x)) continue;
            if (step >= 86400) {
                put(x, english.toString(at, QStringLiteral("d MMM")), QStringLiteral("time"));
            } else if (first == last || named(day, time)) {
                put(x, english.toString(at, QStringLiteral("HH:mm")), QStringLiteral("time"));
            } else if (put(x, english.toString(at, QStringLiteral("d MMM HH:mm")), QStringLiteral("time"))) {
                dated << time;
            }
        }
    }
    std::sort(labels.begin(), labels.end(), [](const Label &a, const Label &b) { return a.left < b.left; });
    QVariantList out;
    for (const Label &label : std::as_const(labels)) out << label.tick;
    return out;
}

QString TimelineController::sentence() const
{
    if (m_answer.isEmpty()) return {};
    const qint64 waited = m_answer.value("waited").toObject().value("seconds").toInteger();
    return waited > 0 ? "Agents waited for you " + lasted(waited) : QStringLiteral("No agent waited for you.");
}

QString TimelineController::longest() const
{
    const QJsonObject longest = m_answer.value("waited").toObject().value("longest").toObject();
    if (longest.isEmpty()) return {};
    QString name = line(m_lane.value(longest.value("session_id").toString()).value("name"));
    if (name.isEmpty()) name = QStringLiteral("Not available");
    if (name.size() > 40) name = name.left(40) + QChar(0x2026);
    return "Longest: " + lasted(longest.value("seconds").toInteger()) + " (" + name + ", " + when(secondsOf(longest.value("from")), dated()) + ")";
}

QString TimelineController::shortWords() const
{
    if (!m_short) return {};
    return m_short == 1 ? QStringLiteral("1 agent ran for under a minute.") : QStringLiteral("%1 agents ran for under a minute.").arg(m_short);
}

QString TimelineController::note() const
{
    QStringList out;
    const double states = secondsOf(m_answer.value("states_since"));
    if (states && m_shownFrom.isValid() && double(m_shownFrom.toSecsSinceEpoch()) < states) out << "Nothing recorded before " + when(states, true) + '.';
    const int more = m_answer.value("more_lanes").toInt();
    if (more > 0) out << (more == 1 ? QStringLiteral("1 less busy agent is not shown.") : QStringLiteral("%1 less busy agents are not shown.").arg(more));
    for (const auto &value : m_answer.value("notes").toArray())
        if (const QString text = line(value); !text.isEmpty()) out << text;
    return out.join(' ');
}

QList<LanePiece> TimelineController::drawnOf(const QString &session) const
{
    auto pieces = m_drawn.value(session).pieces.value<QList<LanePiece>>();
    // The axis may begin after an agent of under a minute, or after one that only stayed finished.
    pieces.removeIf([this](const LanePiece &p) { return p.to <= m_time.from; });
    return sy::barOf(pieces, m_time, m_width);
}

QVariantList TimelineController::barOf(const QString &session) const
{
    QVariantList out;
    for (const LanePiece &p : drawnOf(session)) out << QVariantMap{{"kind", p.kind}, {"x", m_time.place(p.from)}, {"width", m_time.place(p.to) - m_time.place(p.from)}};
    return out;
}

QString TimelineController::words(const QString &session, const LanePiece &piece) const
{
    const QJsonObject lane = m_lane.value(session), given = lane.value("pieces").toArray().at(piece.index).toObject();
    const QString range = when(piece.from, dated()) + " to " + when(piece.to, dated());
    const bool several = piece.waits > 1;
    QStringList out{several ? range + QStringLiteral(": %1 waits, ").arg(piece.waits) + lasted(qint64(piece.waited)) + " in all"
                            : range + " (" + lasted(qint64(piece.to - piece.from)) + "): " + kindWord(piece.kind, line(given.value("reason")))};
    const QString step = several ? QString() : line(given.value("step"));
    if (!step.isEmpty()) out << "Step: " + step;
    int told = 0;
    for (const auto &value : lane.value("marks").toArray()) {
        const QJsonObject mark = value.toObject();
        const QString kind = mark.value("kind").toString(), text = line(mark.value("text"));
        const double at = secondsOf(mark.value("at"));
        if (kind == "subagent" || at < piece.from || at >= piece.to || ++told > eventsTold) continue;
        out << when(at, dated()) + ' ' + markWord(kind) + (text.isEmpty() ? QString() : ": " + text);
    }
    return out.join('\n');
}

const LanePiece *TimelineController::pieceAt(const QList<LanePiece> &pieces, double x) const
{
    if (pieces.isEmpty()) return nullptr;
    const double pixel = 1.0 / m_width, first = m_time.place(pieces.first().from), last = std::max(m_time.place(pieces.last().to), first + 8 * pixel);
    if (x < first || x > last) return nullptr;
    // A wait is drawn over its neighbours, so it is found first.
    const LanePiece *found = nullptr;
    for (const LanePiece &p : pieces) {
        const bool asks = p.kind == QLatin1String("waited");
        // The last one fills the bar, which is never narrower than 8 pixels.
        const double a = m_time.place(p.from), b = &p == &pieces.last() ? last : std::max(m_time.place(p.to), a + (asks ? narrowestWait : 1) * pixel);
        if (x < a || x > b) continue;
        found = &p;
        if (asks) break;
    }
    return found;
}

QString TimelineController::at(const QString &session, double x) const
{
    if (x < 0 || x > 1) return {};
    const auto pieces = drawnOf(session);
    const TimeAxis::Break *folded = m_time.breakAt(x);
    // Only an agent that was there for a moment in it is drawn over the band.
    if (folded && !(!pieces.isEmpty() && folded->holds(pieces.first().from, pieces.last().to) && pieceAt(pieces, x)))
        return "Nothing happened for " + roughly(folded->to - folded->from);
    if (pieces.isEmpty()) return {};
    if (const LanePiece *found = pieceAt(pieces, x)) return words(session, *found);
    if (x < m_time.place(pieces.first().from) || x > m_time.place(pieces.last().to)) return {};
    const double time = m_time.time(x);
    for (const auto &value : m_answer.value("gaps").toArray()) {
        const QJsonObject gap = value.toObject();
        const double a = secondsOf(gap.value("from")), b = secondsOf(gap.value("to"));
        if (time >= a && time <= b) return when(a, dated()) + " to " + when(b, dated()) + " (" + lasted(qint64(b - a)) + "): not recorded";
    }
    return {};
}

void TimelineController::keep(const QString &session, const QString &text, double time)
{
    m_pickedAt = time;
    m_picked = {{"session", session}, {"title", m_lanes.at(m_lanes.rowOf(session)).value("name")}, {"text", text}, {"open", m_session(session).has_value()}};
    emit pickedChanged();
}

void TimelineController::pick(const QString &session, double x)
{
    const QString text = at(session, x);
    if (text.isEmpty()) return unpick();
    // A wait is drawn wider than it was: what is kept is the piece, not the time under the pointer.
    const auto pieces = drawnOf(session);
    const LanePiece *piece = m_time.breakAt(x) ? nullptr : pieceAt(pieces, x);
    keep(session, text, piece ? (piece->from + piece->to) / 2 : m_time.time(x));
}

void TimelineController::step(const QString &session, int by)
{
    const auto pieces = drawnOf(session);
    if (pieces.isEmpty()) return;
    int to = by > 0 ? 0 : int(pieces.size()) - 1;
    if (m_picked.value("session").toString() == session)
        for (int i = 0; i < pieces.size(); ++i)
            if (m_pickedAt >= pieces[i].from && m_pickedAt <= pieces[i].to) to = std::clamp(i + by, 0, int(pieces.size()) - 1);
    // Not by its place: the middle of a piece may lie in a break.
    keep(session, words(session, pieces[to]), (pieces[to].from + pieces[to].to) / 2);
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
