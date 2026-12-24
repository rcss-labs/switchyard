#include "models/copies.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QLocale>

#include <algorithm>

#include "client/coreclient.h"

namespace sy {

namespace {
constexpr int kAtOnce = 1000; // Core takes no more ids in one call
constexpr int kBringBackDays = 7;

QString str(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).toString(); }
bool flag(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).toBool(); }
QDateTime time(const QJsonObject &o, const char *key)
{
    const QDateTime t = QDateTime::fromString(str(o, key), Qt::ISODateWithMs);
    return t.isValid() ? t : QDateTime::fromString(str(o, key), Qt::ISODate);
}
bool measured(const QJsonObject &copy) { return copy.value("bytes").isDouble(); }

/// A path or a file name may hold line breaks and characters that turn text around: shown so that it reads as it is.
QString visible(const QString &text)
{
    QString out;
    for (const QChar c : text) {
        const ushort u = c.unicode();
        if (u == '\n') out += "\\n";
        else if (u == '\r') out += "\\r";
        else if (u == '\t') out += "\\t";
        else if (u < 0x20 || u == 0x7f || u == 0x200e || u == 0x200f || (u >= 0x202a && u <= 0x202e) || (u >= 0x2066 && u <= 0x2069))
            out += QStringLiteral("\\u{%1}").arg(u, 0, 16);
        else out += c;
    }
    return out;
}
QString lastName(const QString &path) { return path.section('/', -1, -1, QString::SectionSkipEmpty); }

QString size(qint64 bytes)
{
    QString out = QLocale(QLocale::English).formattedDataSize(bytes, 1, QLocale::DataSizeSIFormat);
    return out.replace(QStringLiteral(".0 "), QStringLiteral(" "));
}
QString counted(qsizetype n) { return n == 1 ? QStringLiteral("1 copy") : QStringLiteral("%1 copies").arg(n); }

/// The sum of what is measured ("more than" when a measurement ran out of time), and how many are not.
QPair<QString, int> sum(const QList<QJsonObject> &copies)
{
    qint64 bytes = 0;
    int unmeasured = 0;
    bool partly = false, any = false;
    for (const QJsonObject &c : copies) {
        if (!measured(c)) { ++unmeasured; continue; }
        any = true;
        bytes += c.value("bytes").toInteger();
        partly = partly || flag(c, "at_least");
    }
    return {any ? (partly ? QStringLiteral("more than ") : QString()) + size(bytes) : QString(), unmeasured};
}
QString buttonText(const QList<QJsonObject> &chosen)
{
    const auto [text, unmeasured] = sum(chosen);
    if (text.isEmpty()) return QStringLiteral("Free %1").arg(counted(chosen.size()));
    return "Free " + text + (unmeasured > 0 ? QStringLiteral(" and %1 not measured").arg(unmeasured) : QString());
}
QString sizeText(const QJsonObject &c)
{
    if (!measured(c)) return QStringLiteral("not measured");
    return (flag(c, "at_least") ? QStringLiteral("more than ") : QString()) + size(c.value("bytes").toInteger());
}

/// "infra · DO-4580-ebs-tags"; a scratch folder by its agent or its own name.
QString label(const QJsonObject &c)
{
    const QString folder = visible(lastName(str(c, "path")));
    const QString base = str(c, "kind") == "scratch" || str(c, "project").isEmpty()
        ? (str(c, "session_name").isEmpty() ? folder : visible(str(c, "session_name"))) + QStringLiteral(" \u00b7 scratch folder")
        : visible(lastName(str(c, "project"))) + QStringLiteral(" \u00b7 ") + (str(c, "branch").isEmpty() ? folder : visible(str(c, "branch")));
    const QString host = str(c, "host");
    return host.isEmpty() || host == "local" ? base : base + QStringLiteral(" \u00b7 on ") + visible(host);
}

/// Why a copy is kept, as Core's results say it.
QString words(const QJsonObject &reason)
{
    const QString kind = str(reason, "kind");
    const int n = reason.value("count").toInt();
    auto many = [n](const char *one, const char *more) { return n == 1 ? QStringLiteral("1 ") + one : QStringLiteral("%1 %2").arg(n).arg(more); };
    QStringList names;
    for (const auto &name : reason.value("names").toArray()) names << visible(name.toString());
    // With a count it is not one of Switchyard's agents but a program that stands in the folder.
    if (kind == "agent") return reason.contains("count") ? QStringLiteral("a program is working in this folder") : QStringLiteral("an agent is working here");
    if (kind == "changed") return many("file changed", "files changed");
    if (kind == "untracked") return many("new file", "new files");
    if (kind == "ignored") return many("file git ignores", "files git ignores") + (names.isEmpty() ? QString() : ": " + names.join(", "));
    if (kind == "commits") return many("commit only here", "commits only here");
    if (kind == "no_branch") return QStringLiteral("commits on no branch");
    if (kind == "in_progress") return QStringLiteral("a %1 is not finished").arg(names.isEmpty() ? QStringLiteral("rebase") : names.first());
    if (kind == "locked") return QStringLiteral("locked by you");
    if (kind == "submodules") return QStringLiteral("has submodules");
    if (kind == "scratch") return QStringLiteral("everything here exists only here");
    return QStringLiteral("could not be checked");
}

QString summary(const QJsonObject &c)
{
    const QString merged = str(c, "merged");
    QStringList out;
    if (str(c, "kind") != "scratch") {
        if (merged == "merged") {
            const QDateTime at = time(c, "merged_at");
            const qint64 days = at.isValid() ? at.toLocalTime().date().daysTo(QDate::currentDate()) : -1;
            out << (!at.isValid() ? QStringLiteral("merged") : days <= 0 ? QStringLiteral("merged today")
                    : days == 1 ? QStringLiteral("merged yesterday") : QStringLiteral("merged %1 days ago").arg(days));
        } else if (merged == "empty") out << QStringLiteral("no commits of its own");
        else if (merged == "not_merged") out << QStringLiteral("not merged");
        else out << QStringLiteral("not known to be merged");
    }
    if (flag(c, "removable")) {
        out << QStringLiteral("nothing unsaved");
        if (flag(c, "finishes_agent")) out << QStringLiteral("its agent will be finished");
    } else if (!c.value("only_here").toArray().isEmpty()) {
        for (const auto &reason : c.value("only_here").toArray()) out << words(reason.toObject());
    } else if (merged == "merged" || merged == "empty") {
        out << QStringLiteral("its agent has not finished");
    } else {
        return QStringLiteral("not known to be merged");
    }
    return out.join(QStringLiteral(" \u00b7 "));
}

/// The names of ignored files that can be counted as build output; one that Core cut cannot be sent as it is.
QStringList buildNamesOf(const QJsonObject &c)
{
    QStringList out;
    for (const auto &value : c.value("only_here").toArray()) {
        const QJsonObject reason = value.toObject();
        if (str(reason, "kind") != "ignored") continue;
        for (const auto &path : reason.value("names").toArray()) {
            const QString name = lastName(path.toString());
            if (!name.isEmpty() && path.toString().size() < 200 && !out.contains(name)) out << name;
        }
    }
    out.sort();
    return out;
}

QString nothingCanGo() { return QStringLiteral("Nothing of that can be freed now. The list shows why."); }

QList<QJsonObject> results(const std::optional<QJsonObject> &job)
{
    QList<QJsonObject> out;
    if (job)
        for (const auto &r : job->value("results").toArray()) out << r.toObject();
    return out;
}
}

void CopyIds::set(const QStringList &ids)
{
    const QSet<QString> wanted(ids.begin(), ids.end());
    for (int i = int(m_ids.size()) - 1; i >= 0; --i) {
        if (wanted.contains(m_ids.at(i))) continue;
        beginRemoveRows({}, i, i);
        m_ids.removeAt(i);
        endRemoveRows();
    }
    for (int i = 0; i < ids.size(); ++i) {
        if (i < m_ids.size() && m_ids.at(i) == ids.at(i)) continue;
        if (const int from = int(m_ids.indexOf(ids.at(i), i + 1)); from >= 0) {
            beginMoveRows({}, from, from, {}, i);
            m_ids.move(from, i);
            endMoveRows();
        } else {
            beginInsertRows({}, i, i);
            m_ids.insert(i, ids.at(i));
            endInsertRows();
        }
    }
}

QString CopiesController::shown(const QString &text) const { return visible(text); }
QString shownText(const QString &text) { return visible(text); }

CopiesController::CopiesController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)) {}

void CopiesController::bump()
{
    ++m_revision;
    QStringList listed, gone;
    for (const QJsonObject &c : rows()) listed << str(c, "id");
    for (const auto &entry : std::as_const(m_removed)) gone << str(entry.toObject(), "id");
    m_rowIds.set(listed);
    m_removedIds.set(gone);
    emit changed();
}

void CopiesController::setSupported(bool on)
{
    m_supported = on;
    bump();
    if (on && (m_shown || m_reread)) load();
    m_reread = m_reread && !on;
}

void CopiesController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    if (shown) load();
    else cancel();
}

void CopiesController::load(bool measure)
{
    if (!m_supported) return;
    const int number = ++m_asked;
    ++m_loads;
    bump();
    m_rpc(QStringLiteral("copies.list"), measure ? QJsonObject{{"measure", true}} : QJsonObject{}, [this, number](const RpcResult &r) {
        --m_loads;
        if (r.ok) {
            apply(r.result.toObject(), number);
            m_error.clear();
        } else if (number > m_listTaken) {
            m_error = r.errorMessage;
        }
        bump();
    });
}

void CopiesController::take(const QJsonObject &copies)
{
    apply(copies, ++m_asked);
    bump();
}

bool CopiesController::running() const { return m_job && !str(*m_job, "current").isEmpty(); }
bool CopiesController::busy() const { return m_sending || running() || !m_unknown.isEmpty(); }

bool CopiesController::isOpen(const QString &id) const
{
    if (m_unknown.contains(id)) return true;
    for (const auto &entry : m_removed)
        if (str(entry.toObject(), "id") == id && flag(entry.toObject(), "not_known")) return true;
    for (const QJsonObject &r : results(m_job))
        if (str(r, "id") == id && str(r, "state") == "not_known") return true;
    return false;
}

bool CopiesController::recentJob() const
{
    if (!m_job) return false;
    const QDateTime finished = time(*m_job, "finished_at");
    return !finished.isValid() || finished >= m_startedAt;
}

void CopiesController::apply(const QJsonObject &answer, int number)
{
    const bool wasRunning = running();
    if (number > m_jobTaken) {
        m_jobTaken = number;
        if (answer.value("job").isObject()) m_job = answer.value("job").toObject();
        else m_job.reset();
        m_removed = answer.value("removed").toArray();
        m_measuring = str(answer, "state") == "measuring";
        m_notListed.clear();
        for (const auto &line : answer.value("not_listed").toArray()) m_notListed << "Not listed: " + visible(line.toString());
        if (answer.value("build_names").isObject()) {
            const QJsonObject names = answer.value("build_names").toObject();
            m_buildNames.clear();
            for (auto it = names.begin(); it != names.end(); ++it) m_buildNames.insert(it.key(), it->toVariant().toStringList());
        }
        if (running())
            for (const QJsonObject &r : results(m_job))
                if (str(r, "state") == "removed") m_gone.insert(str(r, "id"));
        // What could not be brought back is no longer said once the entry is gone.
        for (auto it = m_problems.begin(); it != m_problems.end();) {
            const bool listed = it.key().startsWith("agent:") || std::any_of(m_removed.begin(), m_removed.end(), [&](const QJsonValue &v) { return str(v.toObject(), "id") == it.key(); });
            it = listed ? std::next(it) : m_problems.erase(it);
        }
    }
    if (answer.value("copies").isArray() && number > m_listTaken) {
        m_listTaken = number;
        m_loaded = true;
        m_copies.clear();
        m_error.clear();
        // A list made while the job runs still holds what the job removed.
        if (!running()) m_gone.clear();
        QList<QJsonObject> copies;
        for (const auto &value : answer.value("copies").toArray()) {
            const QJsonObject c = value.toObject();
            copies << c;
            m_copies.insert(str(c, "id"), c);
            m_labels.insert(str(c, "id"), label(c));
        }
        sort(copies, str(answer, "state") != "measuring");
        if (!m_unknown.isEmpty() && number > m_lostAt) {
            if (running()) { m_requested = m_unknown; m_notice.clear(); }
            else m_notice = QStringLiteral("The list was read again: what is listed here was on the disk then. What was removed is under Removed.");
            m_unknown.clear();
        }
    }
    // A job that shows up later says itself what happens.
    if (!wasRunning && running()) m_notice.clear();
    if (wasRunning && !running() && m_unknown.isEmpty()) {
        m_requested.clear();
        // Core's list still has the old facts of a copy it kept at the last moment.
        const auto all = results(m_job);
        if (std::any_of(all.begin(), all.end(), [](const QJsonObject &r) { return !flag(r, "removed"); })) load();
    }
}

/// Largest first. Places change only when there is nothing left to measure, so that a row does not move under the pointer.
void CopiesController::sort(const QList<QJsonObject> &copies, bool settled)
{
    QList<QJsonObject> sorted = copies;
    std::sort(sorted.begin(), sorted.end(), [](const QJsonObject &a, const QJsonObject &b) {
        const qint64 x = measured(a) ? a.value("bytes").toInteger() : -1, y = measured(b) ? b.value("bytes").toInteger() : -1;
        if (x != y) return x > y;
        return std::pair(label(a), str(a, "id")) < std::pair(label(b), str(b, "id"));
    });
    QStringList largestFirst;
    for (const QJsonObject &c : sorted) largestFirst << str(c, "id");
    if (settled || m_order.isEmpty()) { m_order = largestFirst; return; }
    QStringList stay;
    for (const QString &id : std::as_const(m_order))
        if (largestFirst.contains(id)) stay << id;
    for (const QString &id : largestFirst)
        if (!stay.contains(id)) stay << id;
    m_order = stay;
}

QList<QJsonObject> CopiesController::rows() const
{
    QList<QJsonObject> out;
    for (const QString &id : m_order)
        if (!m_gone.contains(id) && m_copies.contains(id)) out << m_copies.value(id);
    return out;
}

QList<QJsonObject> CopiesController::removable(const QString &only) const
{
    QList<QJsonObject> out;
    for (const QJsonObject &c : rows())
        if (out.size() < kAtOnce && flag(c, "removable") && !isOpen(str(c, "id")) && (only.isEmpty() || str(c, "id") == only)) out << c;
    return out;
}

QString CopiesController::resultText() const
{
    if (!m_unknown.isEmpty() || !recentJob() || running()) return {};
    const QList<QJsonObject> all = results(m_job);
    if (all.isEmpty() || m_dismissed == m_job->value("results").toArray()) return {};
    int removed = 0;
    QStringList kept, open;
    for (const QJsonObject &r : all) {
        const QString name = m_labels.value(str(r, "id"), QStringLiteral("a copy"));
        if (str(r, "state") == "removed") ++removed;
        else if (str(r, "state") == "kept") {
            QString reason = str(r, "reason").isEmpty() ? QStringLiteral("it was kept") : visible(str(r, "reason"));
            while (reason.endsWith('.')) reason.chop(1);
            kept << name + ", " + reason;
        } else open << name;
    }
    auto first = [](const QStringList &names) {
        const QString shown = names.mid(0, 5).join("; ");
        return names.size() > 5 ? shown + QStringLiteral("; and %1 more").arg(names.size() - 5) : shown;
    };
    QStringList parts;
    const qint64 freed = m_job->value("freed_bytes").toInteger();
    if (removed > 0) parts << (freed > 0 ? "Freed " + size(freed) + "." : "Removed " + counted(removed) + ".");
    else if (open.isEmpty()) parts << QStringLiteral("Nothing was removed.");
    if (!kept.isEmpty())
        parts << QStringLiteral("%1 %2 kept: %3.").arg(counted(kept.size()), kept.size() == 1 ? QStringLiteral("was") : QStringLiteral("were"), first(kept));
    if (!open.isEmpty())
        parts << QStringLiteral("%1: not known yet whether %2 removed (%3).").arg(counted(open.size()), open.size() == 1 ? QStringLiteral("it was") : QStringLiteral("they were"), first(open));
    const int left = m_job->value("total").toInt() - int(all.size());
    if (flag(*m_job, "stopping") && left > 0) parts << QStringLiteral("Stopped before the other %1.").arg(left);
    return parts.join(' ');
}

QVariantMap CopiesController::view() const
{
    const QList<QJsonObject> all = rows();
    const QList<QJsonObject> freeable = removable({});
    const QList<QJsonObject> done = results(m_job);
    QVariantList shown, removed;
    int merged = 0;
    QDateTime oldest;
    for (const QJsonObject &c : all) {
        const QString id = str(c, "id");
        merged += flag(c, "removable");
        const QDateTime at = time(c, "measured_at");
        if (at.isValid() && (!oldest.isValid() || at < oldest)) oldest = at;

        QString state, stateText;
        const auto result = std::find_if(done.begin(), done.end(), [&](const QJsonObject &r) { return str(r, "id") == id; });
        if (running() && str(*m_job, "current") == id) state = "removing", stateText = QStringLiteral("Removing\u2026");
        else if (isOpen(id)) state = "unknown", stateText = QStringLiteral("Not known whether it was removed");
        else if ((running() || m_sending) && result == done.end() && m_requested.contains(id)) state = "waiting", stateText = QStringLiteral("Waiting its turn");
        else if (result != done.end() && str(*result, "state") == "kept" && recentJob() && m_dismissed != m_job->value("results").toArray()) {
            state = "kept";
            stateText = "Kept: " + (str(*result, "reason").isEmpty() ? QStringLiteral("it was kept") : visible(str(*result, "reason")));
        }
        QStringList names;
        for (const auto &reason : c.value("only_here").toArray())
            for (const auto &name : reason.toObject().value("names").toArray()) names << visible(name.toString());
        shown << QVariantMap{{"id", id}, {"label", label(c)}, {"path", visible(str(c, "path"))}, {"summary", summary(c)}, {"names", names},
                             {"size", sizeText(c)}, {"measured", measured(c)}, {"removable", flag(c, "removable")},
                             {"canFree", flag(c, "removable") && !isOpen(id)}, {"state", state}, {"stateText", stateText},
                             {"sessionId", m_session(str(c, "session_id")) ? str(c, "session_id") : QString()},
                             {"project", str(c, "project")}, {"buildNames", str(c, "project").isEmpty() ? QStringList() : buildNamesOf(c)}};
    }
    for (const auto &value : m_removed) {
        const QJsonObject entry = value.toObject();
        const QString id = str(entry, "id");
        removed << QVariantMap{{"id", id}, {"label", label(entry)}, {"path", visible(str(entry, "path"))},
                               {"when", "removed " + QLocale(QLocale::English).toString(time(entry, "removed_at").toLocalTime(), QStringLiteral("d MMM yyyy, HH:mm"))},
                               {"notKnown", flag(entry, "not_known")}, {"restoring", m_restoring.contains(id)}, {"problem", m_problems.value(id)}};
    }
    const auto [total, unmeasured] = sum(all);
    QString totalText = total.isEmpty() ? counted(all.size()) + ", not measured yet"
        : total.left(1).toUpper() + total.mid(1) + " in " + counted(all.size()) + (unmeasured > 0 ? QStringLiteral(", %1 not measured").arg(unmeasured) : QString());
    QString measuredAgo;
    if (const qint64 secs = oldest.isValid() ? oldest.secsTo(QDateTime::currentDateTimeUtc()) : 0; secs > 300)
        measuredAgo = secs < 3600 ? QStringLiteral("measured %1 min ago").arg(secs / 60) : secs < 86400 ? QStringLiteral("measured %1 h ago").arg(secs / 3600)
            : secs < 2 * 86400 ? QStringLiteral("measured 1 day ago") : QStringLiteral("measured %1 days ago").arg(secs / 86400);
    QVariantMap job;
    if (m_job) job = {{"running", running()}, {"done", m_job->value("done").toInt()}, {"total", m_job->value("total").toInt()}, {"stopping", flag(*m_job, "stopping")}};
    return {{"loaded", m_loaded}, {"loading", m_loads > 0}, {"total", m_loaded ? totalText : QString()},
            {"merged", merged == 1 ? QStringLiteral("1 is merged and has no changes") : QStringLiteral("%1 are merged and have no changes").arg(merged)},
            {"measuring", m_measuring}, {"measured", measuredAgo}, {"notListed", m_notListed}, {"notice", m_notice}, {"error", m_error},
            {"result", resultText()}, {"rows", shown}, {"removed", removed}, {"job", job},
            {"button", freeable.isEmpty() ? QString() : buttonText(freeable)}, {"busy", busy()}, {"sending", m_sending}};
}

// ---- freeing --------------------------------------------------------------------------------------------------------

void CopiesController::askFree(const QString &id)
{
    if (busy() || !m_supported) return;
    const QList<QJsonObject> chosen = removable(id);
    if (chosen.isEmpty()) { // it stopped being removable while its menu was open
        m_notice = nothingCanGo();
        bump();
        return;
    }
    m_notice.clear();
    m_confirm = Confirm{chosen, {}, id};
    bump();
}

void CopiesController::toggle(const QString &id)
{
    if (!m_confirm) return;
    if (!m_confirm->excluded.remove(id)) m_confirm->excluded.insert(id);
    bump();
}

void CopiesController::cancel()
{
    if (!m_confirm) return;
    m_confirm.reset();
    bump();
}

QVariantMap CopiesController::confirmation() const
{
    if (!m_confirm) return {};
    // What would be done to the folders: a size alone changes nothing.
    auto what = [](const QList<QJsonObject> &list) {
        QSet<QString> out;
        for (const QJsonObject &c : list) out.insert(QStringList{str(c, "id"), flag(c, "finishes_agent") ? "f" : "", str(c, "path"), str(c, "branch")}.join(QChar(0)));
        return out;
    };
    const bool changed = what(m_confirm->rows) != what(removable(m_confirm->only));
    QList<QJsonObject> chosen;
    QVariantList shown;
    for (const QJsonObject &c : m_confirm->rows) {
        const bool ticked = !m_confirm->excluded.contains(str(c, "id"));
        if (ticked) chosen << c;
        shown << QVariantMap{{"id", str(c, "id")}, {"label", label(c)}, {"path", visible(str(c, "path"))}, {"size", sizeText(c)},
                             {"scratch", str(c, "kind") == "scratch"}, {"finishesAgent", flag(c, "finishes_agent")}, {"ticked", ticked}};
    }
    QStringList warning{QStringLiteral("The folders are deleted, with their build files.")};
    const QList<QJsonObject> &meant = chosen.isEmpty() ? m_confirm->rows : chosen;
    if (std::any_of(meant.begin(), meant.end(), [](const QJsonObject &c) { return str(c, "kind") != "scratch"; }))
        warning << QStringLiteral("Branches and commits stay. A worktree can be brought back for 7 days.");
    if (std::any_of(meant.begin(), meant.end(), [](const QJsonObject &c) { return str(c, "kind") == "scratch"; }))
        warning << QStringLiteral("A scratch folder cannot be brought back.");
    const auto agents = std::count_if(chosen.begin(), chosen.end(), [](const QJsonObject &c) { return flag(c, "finishes_agent"); });
    return {{"title", m_confirm->only.isEmpty() ? QStringLiteral("Free disk space") : QStringLiteral("Free this copy")},
            {"warning", warning.join(' ')}, {"single", !m_confirm->only.isEmpty()}, {"rows", shown},
            {"finishing", agents == 0 ? QString() : agents == 1 ? QStringLiteral("1 agent will be finished") : QStringLiteral("%1 agents will be finished").arg(agents)},
            {"changed", changed}, {"button", chosen.isEmpty() ? QStringLiteral("Free") : buttonText(chosen)},
            {"canFree", !chosen.isEmpty() && !changed && !busy()}};
}

void CopiesController::showNewList()
{
    if (!m_confirm) return;
    const QList<QJsonObject> chosen = removable(m_confirm->only);
    if (chosen.isEmpty()) {
        m_confirm.reset();
        m_notice = nothingCanGo();
    } else {
        m_confirm->rows = chosen;
    }
    bump();
}

void CopiesController::confirm()
{
    if (!confirmation().value("canFree").toBool()) return;
    QStringList ids;
    for (const QJsonObject &c : std::as_const(m_confirm->rows))
        if (!m_confirm->excluded.contains(str(c, "id"))) ids << str(c, "id");
    m_confirm.reset();
    m_sending = true;
    m_requested = QSet<QString>(ids.begin(), ids.end());
    m_dismissed.reset();
    m_job.reset(); // the results of an earlier job say nothing about this one
    m_notice.clear();
    const int number = ++m_asked;
    bump();
    m_rpc(QStringLiteral("copies.free"), {{"ids", QJsonArray::fromStringList(ids)}}, [this, number](const RpcResult &r) {
        m_sending = false;
        if (r.ok) {
            apply(r.result.toObject(), number);
        } else if (!r.sent) {
            m_requested.clear(); // Core refused, or nothing went out
            m_notice = "Nothing was removed: " + r.errorMessage;
            load();
        } else if (!m_requested.isEmpty()) {
            lost(m_requested); // the list is read again with the next connection, not on the dying one
        }
        bump();
    });
}

void CopiesController::lost(const QSet<QString> &ids)
{
    // What already has a result keeps it.
    QSet<QString> open = ids - m_gone;
    for (const QJsonObject &r : results(m_job)) open.remove(str(r, "id"));
    m_unknown.unite(open);
    m_requested.clear();
    m_reread = m_reread || !m_unknown.isEmpty();
    if (m_job) m_job->remove("current");
    m_lostAt = m_asked;
    if (!m_unknown.isEmpty())
        m_notice = QStringLiteral("Core did not answer: it is not known whether the copies were removed. The list is read again when Core answers.");
}

void CopiesController::connectionLost()
{
    // Whatever is still on its way belongs to the old connection.
    m_listTaken = m_jobTaken = ++m_asked;
    if (m_confirm) m_confirm.reset();
    if (m_sending || running()) {
        QSet<QString> ids = m_requested;
        if (ids.isEmpty() && running()) ids.insert(str(*m_job, "current"));
        lost(ids);
    }
    bump();
}

void CopiesController::stop()
{
    if (!running() || flag(*m_job, "stopping")) return;
    const int number = ++m_asked;
    m_rpc(QStringLiteral("copies.stop"), {}, [this, number](const RpcResult &r) {
        if (r.ok) apply(r.result.toObject(), number);
        else m_notice = r.errorMessage;
        bump();
    });
}

void CopiesController::dismissResult()
{
    if (!m_job) return;
    m_dismissed = m_job->value("results").toArray();
    bump();
}

// ---- bringing back --------------------------------------------------------------------------------------------------

void CopiesController::restore(const QString &id)
{
    const bool known = std::any_of(m_removed.begin(), m_removed.end(), [&](const QJsonValue &v) {
        return str(v.toObject(), "id") == id && !flag(v.toObject(), "not_known");
    });
    if (running() || !known || m_restoring.contains(id)) return;
    m_restoring.insert(id);
    m_problems.remove(id);
    const int number = ++m_asked;
    bump();
    m_rpc(QStringLiteral("copies.restore"), {{"id", id}}, [this, id, number](const RpcResult &r) {
        m_restoring.remove(id);
        if (r.ok) apply(r.result.toObject(), number);
        else if (!r.sent) m_problems.insert(id, r.errorMessage);
        else {
            m_reread = true;
            m_problems.insert(id, QStringLiteral("It is not known whether it was brought back. The list is read again."));
        }
        bump();
    });
}

QJsonObject CopiesController::removedOf(const QString &session) const
{
    const auto s = m_session(session);
    for (const auto &value : m_removed) {
        const QJsonObject entry = value.toObject();
        if (str(entry, "session_id") == session || (s && str(entry, "path") == s->path && str(entry, "host") == s->host)) return entry;
    }
    return {};
}

QVariantMap CopiesController::bar(const QString &session) const
{
    const auto s = m_session(session);
    if (!s || !s->copyRemovedAt.isValid()) return {{"shown", false}};
    const bool scratch = s->workspaceKind == WorkspaceKind::Scratch;
    const QJsonObject entry = removedOf(session);
    const QString id = str(entry, "id");
    const QString problem = m_problems.value("agent:" + session, m_problems.value(id));
    return {{"shown", true}, {"scratch", scratch},
            {"words", "Its copy was removed on " + QLocale(QLocale::English).toString(s->copyRemovedAt.toLocalTime().date(), QStringLiteral("d MMM yyyy"))},
            // Offered as long as Core offers it.
            {"offered", m_supported && !scratch && s->copyRemovedAt.secsTo(QDateTime::currentDateTimeUtc()) < kBringBackDays * 86400 && !flag(entry, "not_known")},
            {"restoring", !id.isEmpty() && m_restoring.contains(id)}, {"problem", problem}};
}

void CopiesController::restoreFor(const QString &session)
{
    const QString key = "agent:" + session;
    m_problems.remove(key);
    auto then = [this, session, key] {
        const QJsonObject entry = removedOf(session);
        if (entry.isEmpty()) m_problems.insert(key, m_error.isEmpty() ? QStringLiteral("Switchyard cannot bring this copy back any more.") : m_error);
        else if (flag(entry, "not_known")) m_problems.insert(key, QStringLiteral("It is not known yet whether it was removed."));
        else restore(str(entry, "id"));
        bump();
    };
    if (!removedOf(session).isEmpty()) { then(); return; }
    const int number = ++m_asked;
    m_rpc(QStringLiteral("copies.list"), {}, [this, number, then](const RpcResult &r) {
        if (r.ok) apply(r.result.toObject(), number);
        m_error = r.ok ? QString() : r.errorMessage;
        then();
    });
}

// ---- build output ---------------------------------------------------------------------------------------------------

void CopiesController::countAsBuild(const QString &name, const QString &project)
{
    if (project.isEmpty() || name.isEmpty() || name.contains('/')) return;
    // Core replaces a project's names with what it is sent: the ones it has, and the ones still on their way, go again.
    QSet<QString> names{name};
    for (const QString &n : m_buildNames.value(project)) names.insert(n);
    for (const QSet<QString> &sending : m_sendingNames.value(project)) names.unite(sending);
    m_sendingNames[project] << names;
    QStringList list(names.begin(), names.end());
    list.sort();
    const int number = ++m_asked;
    m_rpc(QStringLiteral("copies.build_names"), {{"project", project}, {"names", QJsonArray::fromStringList(list)}}, [this, project, names, number](const RpcResult &r) {
        m_sendingNames[project].removeOne(names);
        if (r.ok) apply(r.result.toObject(), number);
        else m_notice = r.errorMessage;
        bump();
    });
}

void CopiesController::copyPath(const QString &id) const
{
    if (m_copies.contains(id)) QGuiApplication::clipboard()->setText(str(m_copies.value(id), "path"));
}

} // namespace sy
