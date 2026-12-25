#include "models/logreader.h"

#include <QJsonArray>
#include <QJsonDocument>
#include <QLocale>
#include <QRegularExpression>
#include <QTimeZone>
#include <algorithm>
#include <cmath>

#include "models/question.h" // stepsFromJson
#include "models/questionscontroller.h"
#include "models/spelled.h"

namespace sy {

namespace {
constexpr int kBlock = 500; // of one answer of Core
constexpr qint64 kCopyMax = 1024 * 1024;
constexpr int kOpenMax = 4; // Core keeps as many
const QLatin1String kReadAnew("The file was replaced and was read anew.");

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
        if (m_problem == m_readProblem && !m_problem.isEmpty()) {
            m_problem.clear();
            emit changed();
        }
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
        const QJsonObject file = r.result.toObject().value("file").toObject();
        if (const qint64 g = file.value("generation").toInteger(); g && g < m_generation) return; // overtaken
        took(file);
        dropCache();
        m_problem.clear();
        if (search == m_search && !m_filter.isEmpty()) {
            if (!r.result.toObject().contains("filter")) { // replaced or forgotten: asked for again
                m_after = state();
                m_wanted = {};
                sendFilter();
                emit changed();
                return;
            }
            m_filter = r.result.toObject().value("filter").toObject();
        }
        bringBack();
        show();
        emit changed();
    });
}

// Core closed it, or it restarted: the same file again, at the line where the owner was.
void LogReaderController::reopen()
{
    const QString path = m_file.value("path").toString(), host = m_file.value("host").toString();
    keep(state());
    if (m_current >= 0) m_tabs.removeAt(m_current);
    reset();
    open(path, host);
}

void LogReaderController::stash()
{
    if (m_current < 0) return;
    // A filter still asked for is asked again when the tab is filtered again.
    m_tabs[m_current] = state();
    m_tabs[m_current].looked = ++m_looks;
}

LogReaderController::Tab LogReaderController::state() const
{
    return {m_file, m_filter, m_filter.isEmpty() ? QJsonObject() : m_wanted, m_words, m_pattern, m_follow,
            m_levels, m_spanFrom, m_spanTo, m_first, m_anchor, m_point, 0, m_generation};
}

QString LogReaderController::keyOf(const QJsonObject &file) { return file.value("host").toString() + '\n' + file.value("path").toString(); }

void LogReaderController::keep(const Tab &tab) { m_kept.insert(keyOf(tab.file), tab); }

void LogReaderController::apply(const Tab &tab)
{
    m_words = tab.words;
    m_pattern = tab.pattern;
    m_levels = tab.levels;
    m_spanFrom = tab.spanFrom;
    m_spanTo = tab.spanTo;
    m_follow = tab.follow;
    const bool filtering = !tab.words.isEmpty() || !tab.levels.isEmpty() || tab.spanFrom.isValid();
    if (filtering) {
        m_after = tab;
        sendFilter();
    } else {
        m_place = tab.first;
        m_anchor = tab.anchor;
        m_point = tab.point;
        bringBack();
    }
    watch();
    emit selectionChanged();
    emit controlsChanged();
}

void LogReaderController::restore(const Tab &tab)
{
    m_file = tab.file;
    m_filter = tab.filter;
    m_wanted = tab.wanted;
    m_words = tab.words;
    m_pattern = tab.pattern;
    m_follow = tab.follow;
    m_levels = tab.levels;
    m_spanFrom = tab.spanFrom;
    m_spanTo = tab.spanTo;
    m_first = tab.first;
    m_anchor = tab.anchor;
    m_point = tab.point;
    m_generation = tab.generation;
}

/// Nothing shown; answers on their way land nowhere.
void LogReaderController::reset()
{
    ++m_log;
    ++m_search;
    m_current = -1;
    restore({});
    m_after.reset();
    m_problem.clear();
    m_said.clear();
    m_stale = false;
    m_place = 0;
    m_rest = 0;
    m_poll.stop();
    dropCache();
    m_lines.set({});
}

void LogReaderController::announce()
{
    emit moved();
    emit selectionChanged();
    emit controlsChanged();
    emit changed();
}

QVariantList LogReaderController::tabs() const
{
    QVariantList out;
    for (int i = 0; i < m_tabs.size(); ++i) {
        const QJsonObject file = i == m_current ? m_file : m_tabs.at(i).file;
        const QString host = file.value("host").toString(), name = file.value("path").toString().section('/', -1);
        out << QVariantMap{{"name", spelled((host.isEmpty() ? name : host + ": " + name).simplified())}, {"current", i == m_current}};
    }
    return out;
}

void LogReaderController::showTab(int index)
{
    if (index < 0 || index >= m_tabs.size() || index == m_current) return;
    stash();
    reset();
    m_current = index;
    restore(m_tabs.at(index));
    watch();
    announce();
    show();
    reread(); // what happened to it meanwhile
}

void LogReaderController::open(const QString &path, const QString &host)
{
    if (!m_supported || path.trimmed().isEmpty()) return;
    for (int i = 0; i < m_tabs.size(); ++i) {
        const QJsonObject file = i == m_current ? m_file : m_tabs.at(i).file;
        if (file.value("path").toString() == path && file.value("host").toString() == host) return showTab(i);
    }
    const int before = m_current;
    stash();
    reset();
    announce();
    const int log = m_log;
    QJsonObject params{{"path", path}};
    if (!host.isEmpty()) params.insert("host", host);
    m_rpc(QStringLiteral("logs.open"), params, [this, log, before](const RpcResult &r) {
        if (log != m_log) { // another one was opened meanwhile: this one is not kept
            if (r.ok) m_rpc(QStringLiteral("logs.close"), {{"id", r.result.toObject().value("id")}}, [](const RpcResult &) {});
            return;
        }
        if (!r.ok) {
            showTab(before);
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        m_file = r.result.toObject();
        m_generation = m_file.value("generation").toInteger();
        m_tabs << Tab{m_file};
        m_tabs.last().looked = ++m_looks;
        m_current = int(m_tabs.size()) - 1;
        if (m_tabs.size() > kOpenMax) { // the one looked at longest ago, as Core would
            int oldest = 0;
            for (int i = 1; i < m_current; ++i)
                if (m_tabs.at(i).looked < m_tabs.at(oldest).looked) oldest = i;
            m_rpc(QStringLiteral("logs.close"), {{"id", m_tabs.at(oldest).file.value("id")}}, [](const RpcResult &) {});
            keep(m_tabs.at(oldest));
            m_tabs.removeAt(oldest);
            --m_current;
        }
        emit changed();
        if (const auto kept = m_kept.constFind(keyOf(m_file)); kept != m_kept.constEnd()) {
            const Tab tab = *kept;
            m_kept.erase(kept);
            apply(tab);
        }
        show();
    });
}

void LogReaderController::close()
{
    if (!m_supported) m_tabs.clear();
    else if (!m_file.isEmpty()) {
        m_rpc(QStringLiteral("logs.close"), {{"id", m_file.value("id")}}, [](const RpcResult &) {});
        m_kept.remove(keyOf(m_file));
        if (m_current >= 0) m_tabs.removeAt(m_current);
    }
    const int next = std::min(std::max(0, m_current), int(m_tabs.size()) - 1);
    reset();
    if (next >= 0) return showTab(next);
    announce();
}

bool LogReaderController::current(const QJsonValue &value)
{
    const qint64 generation = value.toInteger();
    if (!generation || generation == m_generation) return true; // a Core that does not say, or nothing new
    if (generation < m_generation) return false;
    const bool first = !m_generation;
    m_generation = generation;
    if (first) return true;
    if (!m_place) m_place = m_first; // back into the file as far as it goes
    m_anchor = m_point = 0;
    if (!m_filter.isEmpty()) // what it matched was in the old file
        m_filter = {{"filter_id", m_filter.value("filter_id")}, {"state", "searching"}, {"matches", 0}, {"generation", generation}};
    dropCache();
    m_lines.set({});
    emit selectionChanged();
    emit forgot();
    return true;
}

// Core refused a number of a file that is no more.
void LogReaderController::readAnew(const QString &said)
{
    if (!said.isEmpty()) say(said);
    m_anchor = m_point = 0;
    emit selectionChanged();
    dropCache();
    m_lines.set({});
    emit forgot();
    reread();
}

void LogReaderController::took(const QJsonObject &file)
{
    if (file.value("generation").toInteger()) { // Core counts: nothing else needs to be guessed
        current(file.value("generation"));
        m_file = file;
        return;
    }
    const auto anew = [](const QJsonObject &f) { return f.value("notes").toArray().contains(QString(kReadAnew)); };
    const bool replaced = file.value("lines").toInteger() < m_file.value("lines").toInteger()
                          || file.value("bytes").toInteger() < m_file.value("bytes").toInteger()
                          || (file.value("state").toString() == "reading" && m_file.value("state").toString() == "ready")
                          || (anew(file) && !anew(m_file));
    m_file = file;
    if (!replaced) return;
    if (!m_place && m_filter.isEmpty()) m_place = m_first;
    m_anchor = m_point = 0;
    dropCache();
    emit selectionChanged();
}

// A replaced file is read from its start: the view goes back to its place as the lines arrive.
void LogReaderController::bringBack()
{
    if (!m_place) return;
    const qint64 place = m_place;
    const bool more = m_filter.isEmpty() ? m_file.value("state").toString() == "reading" : m_filter.value("state").toString() == "searching";
    if (qint64(total()) >= place + m_visible - 1 || !more) m_place = 0;
    move(double(place));
}

void LogReaderController::logChanged(const QJsonObject &file)
{
    if (m_file.isEmpty() || file.value("id") != m_file.value("id")) return;
    if (!m_shown) {
        m_stale = true;
        return;
    }
    if (const qint64 g = file.value("generation").toInteger(); g && g < m_generation) return; // older news
    const qint64 before = qint64(total()), was = m_generation;
    const bool atEnd = m_first >= before - m_visible + 1;
    took(file);
    emit changed();
    if (was && m_generation > was && !m_filter.isEmpty()) return reread(); // the matches of the new file
    if (m_filter.isEmpty()) {
        if (m_place) bringBack();
        else if (m_follow && atEnd && qint64(total()) > before) move(total());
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
    const qint64 was = m_generation;
    const qint64 before = qint64(total());
    const bool atEnd = m_first >= before - m_visible + 1;
    if (!current(filter.value("generation"))) return;
    m_filter = filter;
    emit changed();
    if (m_place) bringBack();
    else if (m_follow && atEnd && qint64(total()) > before) move(total());
    show();
    if (was && m_generation > was) reread(); // the file's own figures too
}

void LogReaderController::dropCache()
{
    m_cache = {};
    m_cacheFirst = 0;
    m_cacheTotal = -1;
    m_fetching = false;
    ++m_reading;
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
    m_place = 0; // the owner chose a place
    move(first);
}

void LogReaderController::scrollBy(double lines)
{
    m_rest += lines;
    const double whole = std::trunc(m_rest);
    if (whole == 0) return;
    m_rest -= whole;
    scrollTo(double(m_first) + whole);
}

void LogReaderController::move(double first)
{
    const qint64 last = std::max<qint64>(1, qint64(total()) - m_visible + 1);
    const qint64 to = std::clamp<qint64>(qint64(std::llround(first)), 1, last);
    if (to == m_first) return;
    m_first = to;
    emit moved();
    show();
}

qint64 LogReaderController::lineAt(qint64 place) const
{
    if (m_filter.isEmpty()) return place;
    const qint64 i = place - m_cacheFirst;
    return m_cacheFirst && i >= 0 && i < m_cache.size() ? m_cache.at(i).toObject().value("n").toInteger() : 0;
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
                               {"level", l.value("level").toString()}, {"text", spelled(l.value("text").toString().left(4000))},
                               {"all", l.value("text").toString().size() > 4000 ? spelled(l.value("text").toString()) : QString()},
                               {"more", l.value("more").toBool()}, {"fields", spelled(fields)},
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
    if (m_generation) params.insert("generation", m_generation);
    const int log = m_log, search = m_search, reading = m_reading;
    m_rpc(QStringLiteral("logs.lines"), params, [this, log, search, reading, from](const RpcResult &r) {
        if (log != m_log || search != m_search || reading != m_reading) return; // of another log, filter or file: it lands nowhere
        m_fetching = false;
        if (!r.ok) {
            if (r.errorCode == -32013) return readAnew(QString());
            m_problem = m_readProblem = r.errorMessage;
            emit changed();
            return;
        }
        const QJsonObject o = r.result.toObject();
        const qint64 g = o.value("generation").toInteger();
        if (g && g != m_generation) { // older is dropped; newer is read again from the start
            if (g > m_generation && current(o.value("generation"))) reread();
            return;
        }
        if (m_problem == m_readProblem && !m_problem.isEmpty()) {
            m_problem.clear();
            emit changed();
        }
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
    if (on) move(total());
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
        dropFilter();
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
            m_problem = r.errorMessage; // a pattern that does not compile
            m_after.reset();
            m_wanted = {};
            // The old matches do not stand under the new words.
            if (!m_filter.isEmpty()) {
                m_rpc(QStringLiteral("logs.filter"), {{"id", m_file.value("id")}}, [](const RpcResult &) {});
                dropFilter();
            }
            emit changed();
            show();
            return;
        }
        if (!current(r.result.toObject().value("generation"))) return reread();
        m_filter = r.result.toObject();
        restart();
        m_lines.set({});
        if (m_after) { // the same filter again: its place and selection too
            m_place = m_after->first;
            m_anchor = m_after->anchor;
            m_point = m_after->point;
            m_after.reset();
            bringBack();
            emit selectionChanged();
        }
        emit changed();
        show();
    });
}

// Every line again, the place staying: the line of the selected match, or of the top one.
void LogReaderController::dropFilter()
{
    const qint64 line = m_filter.isEmpty() ? 0 : m_anchor ? lineAt(m_anchor) : lineAt(m_first);
    ++m_reading;
    m_fetching = false;
    m_filter = {};
    dropCache();
    m_first = 1;
    m_anchor = m_point = 0;
    emit moved();
    if (line) {
        m_anchor = m_point = line;
        move(double(line - m_visible / 3));
    }
    emit selectionChanged();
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
    for (const auto &note : m_file.value("notes").toArray()) notes << spelled(note.toString().simplified());
    const QString shown = spelled(QString(path).replace('\n', ' '));
    return {{"name", shown.section('/', -1)}, {"path", shown}, {"host", spelled(m_file.value("host").toString())}, {"read", progress}, {"state", state},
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
    emit controlsChanged();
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
    static const QRegularExpression number(QStringLiteral("^\\d[\\d, ]*$"));
    static const QRegularExpression when(QStringLiteral("^(?:(\\d{4}-\\d{2}-\\d{2})[ T])?(\\d{1,2}):(\\d{2})(?::(\\d{2})(?:\\.\\d+)?)?Z?$"));
    if (number.match(typed).hasMatch()) {
        const qint64 line = QString(typed).remove(',').remove(' ').toLongLong();
        if (line < 1 || m_file.isEmpty()) return false;
        const bool filtered = !m_filter.isEmpty();
        if (filtered) clearFilter(); // the number is a line of the file, not of the matches
        m_follow = false;
        watch();
        scrollTo(double(line));
        if (filtered) say(QStringLiteral("The filter was taken off to show line %1.").arg(grouped(line)));
        else emit changed();
        return true;
    }
    const auto m = when.match(typed);
    if (!m.hasMatch()) return false;
    // As the log wrote it: no zone, so also not this computer's.
    const QDate day = m.captured(1).isEmpty() ? timeOf(m_file.value("from")).toUTC().date() : QDate::fromString(m.captured(1), Qt::ISODate);
    const QTime time(m.captured(2).toInt(), m.captured(3).toInt(), m.captured(4).toInt());
    if (!day.isValid() || !time.isValid()) return false;
    goTo(QDateTime(day, time, QTimeZone::UTC));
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
        watch();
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
    if (m_generation) params.insert("generation", m_generation);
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
            if (log == m_log && !r.ok && r.errorCode == -32013) return readAnew(QStringLiteral("The file was replaced. Nothing was given."));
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
    copyFrom(from, to, {}, 0, to - from + 1);
}

// Core gives at most 500 lines and 512 KB an answer, so it is asked again until there is all of it.
void LogReaderController::copyFrom(qint64 next, qint64 to, const QStringList &had, qint64 bytes, qint64 wanted)
{
    QJsonObject params{{"id", m_file.value("id")}, {"from_line", next}, {"count", std::min<qint64>(kBlock, to - next + 1)}};
    if (!m_filter.isEmpty()) params.insert("filter_id", m_filter.value("filter_id"));
    if (m_generation) params.insert("generation", m_generation);
    const int log = m_log, search = m_search;
    const qint64 of = m_generation;
    m_rpc(QStringLiteral("logs.lines"), params, [this, log, search, of, next, to, had, bytes, wanted](const RpcResult &r) {
        if (log != m_log || search != m_search) return;
        const QString replaced = QStringLiteral("The file was replaced. Nothing was copied.");
        const qint64 g = r.ok ? r.result.toObject().value("generation").toInteger() : 0;
        if (r.errorCode == -32013 || of != m_generation || (g && g != of)) return readAnew(replaced);
        if (!r.ok) return say(r.errorMessage);
        QStringList text = had;
        qint64 size = bytes, at = next;
        const QJsonArray lines = r.result.toObject().value("lines").toArray();
        bool full = false;
        for (const auto &l : lines) {
            if (at > to) break;
            const QString t = l.toObject().value("text").toString();
            const qint64 more = t.toUtf8().size() + 1;
            if ((full = size + more > kCopyMax)) break;
            size += more;
            text << t;
            ++at;
        }
        if (!full && at <= to && at > next) return copyFrom(at, to, text, size, wanted);
        emit copyRequested(text.join('\n'));
        say(text.size() < wanted ? QStringLiteral("Copied the first %1 of the selected lines; give them to an agent to have all.").arg(grouped(text.size()))
                                 : QStringLiteral("Copied %1 lines.").arg(grouped(text.size())));
    });
}

} // namespace sy
