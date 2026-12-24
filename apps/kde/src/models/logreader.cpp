#include "models/logreader.h"

#include <QJsonArray>
#include <QJsonDocument>
#include <QLocale>
#include <QTimeZone>
#include <algorithm>
#include <cmath>

#include "models/question.h" // stepsFromJson
#include "models/questionscontroller.h"

namespace sy {

namespace {
constexpr int kBlock = 500; // of one answer of Core
constexpr qint64 kCopyMax = 1024 * 1024;

QDateTime timeOf(const QJsonValue &v) { return QDateTime::fromString(v.toString(), Qt::ISODateWithMs); }
/// As the log wrote it: the zone is no zone.
QString logTime(const QDateTime &t, const QString &format) { return QLocale(QLocale::English).toString(t.toUTC(), format); }
QString size(double bytes)
{
    if (bytes >= 1e9) return QStringLiteral("%1 GB").arg(bytes / 1e9, 0, 'f', 1);
    if (bytes >= 1e6) return QStringLiteral("%1 MB").arg(bytes / 1e6, 0, 'f', 1);
    if (bytes >= 1e3) return QStringLiteral("%1 KB").arg(bytes / 1e3, 0, 'f', 0);
    return QStringLiteral("%1 bytes").arg(bytes, 0, 'f', 0);
}
QString grouped(qint64 n) { return QLocale(QLocale::English).toString(n); }
}

LogReaderController::LogReaderController(RpcFunction rpc, QuestionsController *terminals, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_terminals(terminals), m_lines(this)
{
    m_poll.setInterval(2000); // Core looks at a growing file only while the reader asks
    connect(&m_poll, &QTimer::timeout, this, &LogReaderController::poll);
}

void LogReaderController::watch()
{
    if (m_follow && m_shown && !m_file.isEmpty()) {
        if (!m_poll.isActive()) m_poll.start();
    } else {
        m_poll.stop();
    }
}

void LogReaderController::poll()
{
    QJsonObject params{{"id", m_file.value("id")}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    const int log = m_log;
    m_rpc(QStringLiteral("logs.get"), params, [this, log](const RpcResult &r) {
        if (log != m_log) return;
        if (!r.ok) {
            if (r.errorCode == -32001) reopen();
            return;
        }
        const QJsonObject o = r.result.toObject();
        logChanged(o.value("file").toObject());
        if (o.contains("filter")) filterChanged(m_file.value("id").toString(), o.value("filter").toObject());
    });
}

void LogReaderController::setSupported(bool on)
{
    const bool again = m_supported && on && !m_file.isEmpty();
    m_supported = on;
    if (!on) close();
    else if (again) reread(); // a new connection: what did we miss
    emit changed();
}

void LogReaderController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    watch();
    if (shown && m_stale) reread();
}

// After a reconnect, or after events that nobody looked at.
void LogReaderController::reread()
{
    m_stale = false;
    if (m_file.isEmpty()) return;
    if (!m_shown) {
        m_stale = true;
        return;
    }
    QJsonObject params{{"id", m_file.value("id")}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    const int log = m_log, search = m_search;
    m_rpc(QStringLiteral("logs.get"), params, [this, log, search](const RpcResult &r) {
        if (log != m_log) return;
        if (!r.ok) {
            if (r.errorCode == -32001) return reopen();
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        m_file = r.result.toObject().value("file").toObject();
        dropCache();
        if (search == m_search && !m_filter.isEmpty()) {
            if (!r.result.toObject().contains("filter")) { // replaced or forgotten: asked for again
                m_wanted = {};
                sendFilter();
                emit changed();
                return;
            }
            m_filter = r.result.toObject().value("filter").toObject();
        }
        show();
        emit changed();
    });
}

// Core closed it, or it restarted: the same file again, at the line where the owner was.
void LogReaderController::reopen()
{
    const QString path = m_file.value("path").toString(), host = m_file.value("host").toString();
    const qint64 place = m_filter.isEmpty() ? m_first : 1;
    m_file = {};
    open(path, host);
    m_first = place;
    emit moved();
}

void LogReaderController::open(const QString &path, const QString &host)
{
    if (!m_supported || path.trimmed().isEmpty()) return;
    close();
    const int log = m_log;
    QJsonObject params{{"path", path}};
    if (!host.isEmpty()) params.insert("host", host);
    m_rpc(QStringLiteral("logs.open"), params, [this, log](const RpcResult &r) {
        if (log != m_log) { // another one was opened meanwhile: this one is not kept
            if (r.ok) m_rpc(QStringLiteral("logs.close"), {{"id", r.result.toObject().value("id")}}, [](const RpcResult &) {});
            return;
        }
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        m_file = r.result.toObject();
        emit changed();
        show();
    });
}

void LogReaderController::close()
{
    if (!m_file.isEmpty() && m_supported) m_rpc(QStringLiteral("logs.close"), {{"id", m_file.value("id")}}, [](const RpcResult &) {});
    ++m_log;
    ++m_search;
    m_file = {};
    m_filter = {};
    m_wanted = {};
    m_words.clear();
    m_levels.clear();
    m_spanFrom = m_spanTo = {};
    m_problem.clear();
    m_said.clear();
    m_follow = m_stale = false;
    m_poll.stop();
    m_first = 1;
    m_anchor = m_point = 0;
    dropCache();
    m_lines.set({});
    emit moved();
    emit selectionChanged();
    emit changed();
}

void LogReaderController::logChanged(const QJsonObject &file)
{
    if (m_file.isEmpty() || file.value("id") != m_file.value("id")) return;
    if (!m_shown) {
        m_stale = true;
        return;
    }
    const bool replaced = file.value("lines").toInteger() < m_file.value("lines").toInteger();
    m_file = file;
    if (replaced) dropCache();
    emit changed();
    if (m_filter.isEmpty()) {
        if (m_follow) scrollTo(total());
        show();
    }
}

void LogReaderController::filterChanged(const QString &id, const QJsonObject &filter)
{
    if (m_file.isEmpty() || id != m_file.value("id").toString() || filter.value("filter_id") != m_filter.value("filter_id")) return;
    if (!m_shown) {
        m_stale = true;
        return;
    }
    m_filter = filter;
    emit changed();
    if (m_follow) scrollTo(total());
    show();
}

void LogReaderController::dropCache()
{
    m_cache = {};
    m_cacheFirst = 0;
    m_cacheTotal = -1;
    m_fetching = false;
}

double LogReaderController::total() const
{
    if (!m_filter.isEmpty()) {
        // The first million matches are kept.
        return double(std::min<qint64>(m_filter.value("matches").toInteger(), 1000000));
    }
    return double(m_file.value("lines").toInteger());
}

void LogReaderController::setVisibleLines(int count)
{
    count = std::clamp(count, 1, 300);
    if (count == m_visible) return;
    m_visible = count;
    show();
}

void LogReaderController::scrollTo(double first)
{
    const qint64 last = std::max<qint64>(1, qint64(total()) - m_visible + 1);
    const qint64 to = std::clamp<qint64>(qint64(std::llround(first)), 1, last);
    if (to == m_first) return;
    m_first = to;
    emit moved();
    show();
}

bool LogReaderController::put()
{
    const qint64 all = qint64(total());
    const qint64 end = std::min(all, m_first + m_visible - 1);
    QList<PlanRows::Row> rows;
    bool missing = false;
    for (qint64 at = m_first; at <= end; ++at) {
        const qint64 i = at - m_cacheFirst;
        if (m_cacheFirst == 0 || i < 0 || i >= m_cache.size()) {
            missing = true;
            break;
        }
        const QJsonObject l = m_cache.at(i).toObject();
        const qint64 n = l.value("n").toInteger();
        const QDateTime time = timeOf(l.value("at"));
        QString fields;
        if (const auto f = l.value("fields"); f.isObject()) fields = QString::fromUtf8(QJsonDocument(f.toObject()).toJson(QJsonDocument::Indented)).trimmed();
        const qint64 cut = l.value("cut").toInteger();
        rows << PlanRows::Row{QString::number(at),
                              {{"at", double(at)}, {"number", grouped(n)}, {"time", time.isValid() ? logTime(time, QStringLiteral("HH:mm:ss")) : QString()},
                               {"level", l.value("level").toString()}, {"text", l.value("text").toString().left(4000)},
                               {"more", l.value("more").toBool()}, {"fields", fields},
                               {"cut", cut ? "cut, " + size(double(cut)) + " in all" : QString()}}};
    }
    // Very long lines make an answer shorter than the screen: what there is of it is shown.
    if (!missing || !rows.isEmpty()) m_lines.set(rows);
    return !missing;
}

/// Puts the lines on screen there from what is held, and asks Core when that does not have them.
void LogReaderController::show()
{
    if (!m_file.isEmpty() && !put()) fetch();
}

void LogReaderController::fetch(bool exact)
{
    if (m_fetching || !m_shown) return; // one at a time; the answer asks again if the view has moved
    m_fetching = true;
    const qint64 from = std::max<qint64>(1, exact ? m_first : m_first - 100);
    QJsonObject params{{"id", m_file.value("id")}, {"from_line", from}, {"count", std::min(kBlock, m_visible + 250)}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    const int log = m_log, search = m_search;
    m_rpc(QStringLiteral("logs.lines"), params, [this, log, search, from](const RpcResult &r) {
        if (log != m_log || search != m_search) return; // of another log or filter: it lands nowhere
        m_fetching = false;
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        const QJsonObject o = r.result.toObject();
        m_cache = o.value("lines").toArray();
        m_cacheFirst = o.value("first").toInteger();
        if (put()) return;
        // The view moved on, or long lines before it filled the answer: ask from its first line, once.
        if (from != m_first) fetch(true);
    });
}

void LogReaderController::setFollow(bool on)
{
    if (on == m_follow) return;
    m_follow = on;
    watch();
    if (on) scrollTo(total());
    emit changed();
}

void LogReaderController::filter(const QString &text, bool pattern, const QStringList &levels)
{
    m_words = text;
    m_pattern = pattern;
    m_levels = levels;
    sendFilter();
}

void LogReaderController::sendFilter()
{
    if (m_file.isEmpty()) return;
    QJsonObject params{{"id", m_file.value("id")}};
    if (!m_words.isEmpty()) params.insert(m_pattern ? "pattern" : "words", m_words);
    if (!m_levels.isEmpty()) params.insert("levels", QJsonArray::fromStringList(m_levels));
    if (m_spanFrom.isValid()) {
        params.insert("from", m_spanFrom.toUTC().toString(Qt::ISODate));
        params.insert("to", m_spanTo.toUTC().toString(Qt::ISODate));
    }
    if (params == m_wanted) return;
    const bool searching = m_wanted.size() > 1;
    m_wanted = params;
    const int log = m_log, search = ++m_search;
    m_problem.clear();
    m_said.clear();
    const auto restart = [this] {
        dropCache();
        m_first = 1;
        m_anchor = m_point = 0;
        emit moved();
        emit selectionChanged();
    };
    if (params.size() == 1) { // nothing to filter by: every line again
        // A filter with nothing set is how Core is told to end the search.
        if (searching || !m_filter.isEmpty()) m_rpc(QStringLiteral("logs.filter"), params, [](const RpcResult &) {});
        m_fetching = false;
        m_filter = {};
        restart();
        show();
        emit changed();
        return;
    }
    m_fetching = true; // no lines are asked for until the new filter has its id
    emit changed();
    m_rpc(QStringLiteral("logs.filter"), params, [this, log, search, restart](const RpcResult &r) {
        if (log != m_log || search != m_search) return;
        m_fetching = false;
        if (!r.ok) {
            m_problem = r.errorMessage; // a pattern that does not compile: what was shown stays
            m_wanted = {};
            emit changed();
            show();
            return;
        }
        m_filter = r.result.toObject();
        restart();
        m_lines.set({});
        emit changed();
        show();
    });
}

QString LogReaderController::matches() const
{
    if (m_filter.isEmpty()) return {};
    const qint64 n = m_filter.value("matches").toInteger();
    const QString state = m_filter.value("state").toString();
    QString out = grouped(n) + (n == 1 ? " match" : " matches");
    if (state == "searching") out += QStringLiteral(", searching");
    else if (state == "too_many") out = "The first " + grouped(1000000) + " matches are kept";
    return out;
}

QString LogReaderController::matchedSize() const
{
    return m_filter.isEmpty() ? QString() : size(double(m_filter.value("matched_bytes").toInteger()));
}

QVariantMap LogReaderController::file() const
{
    if (m_file.isEmpty()) return {};
    const QString path = m_file.value("path").toString(), state = m_file.value("state").toString();
    const double bytes = double(m_file.value("bytes").toInteger()), read = double(m_file.value("read_bytes").toInteger());
    QString progress = size(bytes) + ", " + grouped(m_file.value("lines").toInteger()) + " lines";
    if (state == "reading") progress = "read " + size(read) + " of " + size(bytes) + ", " + grouped(m_file.value("lines").toInteger()) + " lines";
    else if (state == "failed") progress = QStringLiteral("could not be read");
    QStringList notes;
    for (const auto &note : m_file.value("notes").toArray()) notes << note.toString().simplified();
    QString shown = path;
    shown.replace('\n', ' ');
    return {{"name", shown.section('/', -1)}, {"path", shown}, {"host", m_file.value("host").toString()}, {"read", progress}, {"state", state},
            {"notes", notes}, {"growing", m_file.value("growing").toBool()}};
}

QJsonObject LogReaderController::buckets() const
{
    const QJsonObject of = m_filter.value("buckets").toObject();
    return of.isEmpty() ? m_file.value("buckets").toObject() : of;
}

QVariantList LogReaderController::bars() const
{
    const QJsonObject b = buckets();
    const QJsonArray counts = b.value("counts").toArray();
    double most = 1;
    for (const auto &c : counts) most = std::max(most, c.toArray().at(0).toDouble());
    const QDateTime start = timeOf(b.value("start"));
    const qint64 seconds = b.value("seconds").toInteger();
    QVariantList out;
    for (int i = 0; i < counts.size(); ++i) {
        const QJsonArray c = counts.at(i).toArray();
        out << QVariantMap{{"total", c.at(0).toDouble() / most},
                           {"errors", c.at(1).toDouble() / most},
                           {"warnings", c.at(2).toDouble() / most},
                           {"tip", logTime(start.addSecs(i * seconds), QStringLiteral("d MMM HH:mm")) + ": " + grouped(c.at(0).toInteger()) + " lines, "
                                       + grouped(c.at(1).toInteger()) + " errors, " + grouped(c.at(2).toInteger()) + " warnings"}};
    }
    return out;
}

void LogReaderController::keepSpan(int fromBar, int toBar)
{
    const QJsonObject b = buckets();
    const QDateTime start = timeOf(b.value("start"));
    const qint64 seconds = b.value("seconds").toInteger();
    const int count = int(b.value("counts").toArray().size());
    if (!start.isValid() || count == 0) return;
    const int a = std::clamp(std::min(fromBar, toBar), 0, count - 1), z = std::clamp(std::max(fromBar, toBar), 0, count - 1);
    m_spanFrom = start.addSecs(a * seconds);
    m_spanTo = start.addSecs((z + 1) * seconds);
    sendFilter();
}

void LogReaderController::clearSpan()
{
    m_spanFrom = m_spanTo = {};
    sendFilter();
}

void LogReaderController::clearFilter()
{
    m_words.clear();
    m_levels.clear();
    m_spanFrom = m_spanTo = {};
    sendFilter();
}

void LogReaderController::goToBar(int bar)
{
    const QJsonObject b = buckets();
    const QDateTime start = timeOf(b.value("start"));
    if (start.isValid()) goTo(start.addSecs(bar * b.value("seconds").toInteger()));
}

bool LogReaderController::goToTime(const QString &text)
{
    const QString typed = text.trimmed();
    QDateTime at;
    for (const char *format : {"yyyy-MM-dd HH:mm:ss", "yyyy-MM-dd HH:mm"}) {
        const QDateTime t = QDateTime::fromString(typed, QLatin1String(format));
        if (!at.isValid() && t.isValid()) at = QDateTime(t.date(), t.time(), QTimeZone::UTC);
    }
    for (const char *format : {"HH:mm:ss", "HH:mm", "H:mm"}) {
        const QTime t = QTime::fromString(typed, QLatin1String(format));
        const QDateTime from = timeOf(m_file.value("from"));
        if (!at.isValid() && t.isValid() && from.isValid()) at = QDateTime(from.toUTC().date(), t, QTimeZone::UTC);
    }
    if (!at.isValid()) return false;
    goTo(at);
    return true;
}

void LogReaderController::goTo(const QDateTime &time)
{
    if (m_file.isEmpty()) return;
    QJsonObject params{{"id", m_file.value("id")}, {"time", time.toUTC().toString(Qt::ISODate)}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    const int log = m_log, search = m_search;
    m_rpc(QStringLiteral("logs.at"), params, [this, log, search](const RpcResult &r) {
        if (log != m_log || search != m_search || !r.ok) return;
        m_follow = false;
        scrollTo(double(r.result.toObject().value("line").toInteger()));
        emit changed();
    });
}

void LogReaderController::select(double at, bool extend)
{
    const qint64 n = qint64(at);
    if (n < 1) return;
    if (!extend || m_anchor == 0) m_anchor = n;
    m_point = n;
    emit selectionChanged();
}

void LogReaderController::say(const QString &what)
{
    m_said = what;
    emit changed();
}

void LogReaderController::give(const QString &session, bool everything)
{
    if (m_file.isEmpty()) return;
    QJsonObject params{{"id", m_file.value("id")}, {"session_id", session}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    if (!everything) {
        if (m_anchor == 0) return;
        params.insert("from_line", std::min(m_anchor, m_point));
        params.insert("to_line", std::max(m_anchor, m_point));
    }
    // Nothing is put into a line the owner has not sent.
    if (m_terminals->lineStands(session)) {
        say(QuestionsController::lineStandsText());
        return;
    }
    const quint64 seen = m_terminals->inputsOf(session);
    const quint64 terminal = m_terminals->reserve(session);
    if (terminal == 0) {
        say(QStringLiteral("This agent's terminal cannot be typed into now. Nothing was given."));
        return;
    }
    say(QStringLiteral("Writing the file\u2026"));
    const int log = m_log;
    m_rpc(QStringLiteral("logs.give"), params, [this, session, terminal, seen, log](const RpcResult &r) {
        const auto steps = r.ok ? stepsFromJson(r.result.toObject().value("type").toArray()) : std::nullopt;
        if (!steps) {
            m_terminals->typeSteps(session, terminal, {}, [](const QString &) {}); // gives the terminal back
            if (log == m_log) say(r.ok ? QStringLiteral("This app does not know how to type its path. Nothing was typed.") : r.errorMessage);
            return;
        }
        const bool cut = r.result.toObject().value("cut").toBool();
        m_terminals->typeMessage(session, terminal, *steps, seen, [this, cut, log](const QString &problem) {
            if (log != m_log) return;
            say(!problem.isEmpty() ? problem : cut ? QStringLiteral("Only the first 25 MB were given. The path is in the message field.")
                                                   : QStringLiteral("Given. The path is in the agent's message field; you send it."));
        });
    });
}

// Copies what Core sends, up to 1 MB; more is what "Give to an agent" is for.
void LogReaderController::copySelected()
{
    if (m_file.isEmpty() || m_anchor == 0) return;
    const qint64 from = std::min(m_anchor, m_point), to = std::max(m_anchor, m_point);
    QJsonObject params{{"id", m_file.value("id")}, {"from_line", from}, {"count", std::min<qint64>(kBlock, to - from + 1)}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    const int log = m_log, search = m_search;
    m_rpc(QStringLiteral("logs.lines"), params, [this, log, search, wanted = to - from + 1](const RpcResult &r) {
        if (log != m_log || search != m_search) return;
        if (!r.ok) return say(r.errorMessage);
        QStringList text;
        qint64 bytes = 0;
        for (const auto &l : r.result.toObject().value("lines").toArray()) {
            if (text.size() >= wanted) break;
            const QString t = l.toObject().value("text").toString();
            bytes += t.toUtf8().size() + 1;
            if (bytes > kCopyMax) break;
            text << t;
        }
        emit copyRequested(text.join('\n'));
        say(text.size() < wanted ? QStringLiteral("Copied the first %1 of the selected lines; give them to an agent to have all.").arg(text.size())
                                 : QStringLiteral("Copied %1 lines.").arg(text.size()));
    });
}

} // namespace sy
