#include "models/search.h"

#include <QDateTime>
#include <QJsonArray>

#include "client/wire.h"

namespace sy {

namespace {
constexpr int kPage = 100;
const QString kMark = QStringLiteral("<span style=\"background-color: #70f57400\"><b>%1</b></span>");

QString day(const QString &at, const QString &format)
{
    const QDateTime time = QDateTime::fromString(at, Qt::ISODate);
    return time.isValid() ? time.toLocalTime().toString(format) : QString();
}
QString agentName(const QString &agent) { return agent == "codex" ? QStringLiteral("Codex") : QStringLiteral("Claude Code"); }
QString joined(QStringList parts)
{
    parts.removeAll(QString());
    return parts.join(QStringLiteral(" \u00b7 "));
}
QString plainOf(const QJsonArray &spans)
{
    QString out;
    for (const auto &value : spans) out += value.toObject().value("text").toString();
    return out;
}
QString bytes(double n)
{
    if (n >= 1e9) return QStringLiteral("%1 GB").arg(n / 1e9, 0, 'f', 1);
    if (n >= 1e6) return QStringLiteral("%1 MB").arg(n / 1e6, 0, 'f', 0);
    return QStringLiteral("%1 kB").arg(n / 1e3, 0, 'f', 0);
}
QList<QJsonObject> objects(const QJsonValue &list)
{
    QList<QJsonObject> out;
    for (const auto &value : list.toArray()) out << value.toObject();
    return out;
}
} // namespace

QString markedHtml(const QJsonArray &spans)
{
    const bool rtl = plainOf(spans).isRightToLeft();
    QString out = QStringLiteral("<div%1 style=\"white-space: pre-wrap\">").arg(rtl ? QStringLiteral(" dir=\"rtl\"") : QString());
    for (const auto &value : spans) {
        const QJsonObject span = value.toObject();
        // Line breaks are <br>: a "\n" after a marked word would carry its background over the next line.
        const QString text = span.value("text").toString().toHtmlEscaped().replace(QLatin1Char('\n'), QStringLiteral("<br>"));
        out += span.value("mark").toBool() ? kMark.arg(text) : text;
    }
    return out + QStringLiteral("</div>");
}

QVariant MessagesModel::data(const QModelIndex &index, int role) const
{
    if (index.row() < 0 || index.row() >= m_rows.size()) return {};
    const QJsonObject &m = m_rows[index.row()];
    switch (role) {
    case NumberRole: return m.value("n").toInt();
    case KindRole: return m.value("kind").toString();
    case HtmlRole: return markedHtml(m.value("text").toArray());
    case RtlRole: {
        const QString kind = m.value("kind").toString();
        return kind != "command" && kind != "output" && plainOf(m.value("text").toArray()).isRightToLeft();
    }
    case CutRole: return m.value("cut").toBool();
    case FirstRole: return plainOf(m.value("text").toArray()).section(QLatin1Char('\n'), 0, 0);
    case AtRole: return day(m.value("at").toString(), QStringLiteral("d MMM yyyy, HH:mm"));
    }
    return {};
}

QHash<int, QByteArray> MessagesModel::roleNames() const
{
    return {{NumberRole, "n"}, {KindRole, "kind"}, {HtmlRole, "html"}, {RtlRole, "rtl"}, {CutRole, "cut"}, {AtRole, "at"}, {FirstRole, "first"}};
}

void MessagesModel::reset(const QList<QJsonObject> &rows)
{
    beginResetModel();
    m_rows = rows;
    endResetModel();
}

void MessagesModel::prepend(const QList<QJsonObject> &rows)
{
    if (rows.isEmpty()) return;
    beginInsertRows({}, 0, int(rows.size()) - 1);
    m_rows = rows + m_rows;
    endInsertRows();
}

void MessagesModel::append(const QList<QJsonObject> &rows)
{
    if (rows.isEmpty()) return;
    beginInsertRows({}, int(m_rows.size()), int(m_rows.size() + rows.size()) - 1);
    m_rows += rows;
    endInsertRows();
}

int MessagesModel::rowOf(int n) const
{
    for (int i = 0; i < m_rows.size(); ++i)
        if (m_rows[i].value("n").toInt() == n) return i;
    return -1;
}

QVariant HitsModel::data(const QModelIndex &index, int role) const
{
    if (role != Qt::UserRole + 1 || index.row() < 0 || index.row() >= m_rows.size()) return {};
    return m_rows[index.row()];
}

void HitsModel::assign(const QVariantList &rows)
{
    bool added = !m_rows.isEmpty() && rows.size() >= m_rows.size();
    for (qsizetype i = 0; added && i < m_rows.size(); ++i) added = rows[i].toMap().value("key") == m_rows[i].toMap().value("key");
    if (!added) {
        if (rows == m_rows) return;
        beginResetModel();
        m_rows = rows;
        endResetModel();
        return;
    }
    for (qsizetype i = 0; i < m_rows.size(); ++i) {
        if (m_rows[i] == rows[i]) continue;
        m_rows[i] = rows[i];
        emit dataChanged(index(int(i)), index(int(i)));
    }
    if (rows.size() == m_rows.size()) return;
    beginInsertRows({}, int(m_rows.size()), int(rows.size()) - 1);
    m_rows = rows;
    endInsertRows();
}

SearchController::SearchController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc))
{
    connect(this, &SearchController::resultsChanged, this, [this] { m_results.assign(hits()); });
    m_pause.setSingleShot(true);
    m_pause.setInterval(250);
    connect(&m_pause, &QTimer::timeout, this, [this] { run(0); });
}

void SearchController::setSupported(bool on)
{
    if (m_supported == on) return;
    m_supported = on;
    emit changed();
}

void SearchController::queryChanged_()
{
    ++m_asked; // what is on its way is for other words
    m_searching = false;
    m_problem.clear();
    emit queryChanged();
    emit changed();
    if (m_words.trimmed().isEmpty()) {
        m_pause.stop();
        m_hits.clear();
        m_answered = m_more = false;
        m_notSearched.clear();
        emit resultsChanged();
        return;
    }
    m_pause.start();
}

void SearchController::run(int offset)
{
    QJsonObject params{{"words", m_words.trimmed()}};
    if (!m_project.isEmpty()) params.insert("project", m_project);
    if (!m_agent.isEmpty()) params.insert("agent", m_agent);
    if (!m_host.isEmpty()) params.insert("host", m_host);
    if (m_days > 0) params.insert("since", formatTime(QDateTime::currentDateTimeUtc().addDays(-m_days)));
    if (m_inOutput) params.insert("in_output", true);
    if (offset > 0) params.insert("offset", offset);
    m_searching = true;
    emit changed();
    m_rpc(QStringLiteral("search.query"), params, [this, offset, asked = m_asked](const RpcResult &r) {
        // A late answer never replaces a newer one.
        if (asked != m_asked) return;
        m_searching = false;
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        const QJsonObject found = r.result.toObject();
        if (offset == 0) m_hits.clear();
        for (const QJsonObject &hit : objects(found.value("hits")))
            if (std::none_of(m_hits.cbegin(), m_hits.cend(), [&](const QJsonObject &h) { return h.value("key") == hit.value("key"); })) m_hits << hit;
        m_answered = true;
        m_more = found.value("more").toBool();
        QStringList others;
        for (const auto &value : found.value("not_searched").toArray()) others << value.toString();
        m_notSearched = others.join(QStringLiteral(", "));
        takeStatus(found.value("status").toObject());
        if (!indexing() && m_status.value("conversations").toInt() > 0) m_filled = true;
        emit resultsChanged();
        emit changed();
    });
}

void SearchController::moreResults()
{
    // While new words wait for the pause, what is shown is for the old ones.
    if (m_more && !m_searching && !m_pause.isActive()) run(int(m_hits.size()));
}

QVariantList SearchController::hits() const
{
    QVariantList out;
    for (const QJsonObject &h : m_hits) {
        QVariantList lines;
        for (const auto &line : h.value("lines").toArray())
            lines << QVariantMap{{"html", markedHtml(line.toArray())}, {"rtl", plainOf(line.toArray()).isRightToLeft()}};
        out << QVariantMap{{"key", h.value("key").toString()}, {"title", h.value("title").toString()},
                           {"rtl", h.value("title").toString().isRightToLeft()},
                           {"about", joined({day(h.value("at").toString(), QStringLiteral("d MMM yyyy")), h.value("project").toString(), agentName(h.value("agent").toString())})},
                           {"lines", lines}, {"message", h.value("message").toInt()}, {"gone", h.value("gone").toBool()},
                           {"folderExists", h.value("folder_exists").toBool()}, {"folder", h.value("folder").toString()},
                           {"sessionId", h.value("session_id").toString()}};
    }
    return out;
}

void SearchController::takeStatus(const QJsonObject &status)
{
    if (status.isEmpty()) return;
    m_status = status;
    if (status.contains("projects")) {
        m_projects.clear();
        for (const auto &value : status.value("projects").toArray()) m_projects << value.toString();
    }
    emit statusChanged();
}

double SearchController::progress() const
{
    const double total = m_status.value("bytes_total").toDouble();
    return total > 0 ? m_status.value("bytes_done").toDouble() / total : 0;
}

QString SearchController::indexLine() const
{
    if (m_status.isEmpty()) return {};
    if (indexing())
        return QStringLiteral("Reading old conversations: %1 of %2 files").arg(m_status.value("files_done").toInt()).arg(m_status.value("files_total").toInt());
    const int n = m_status.value("conversations").toInt();
    return QStringLiteral("%1 %2 indexed, %3").arg(n).arg(n == 1 ? "conversation" : "conversations", bytes(m_status.value("index_bytes").toDouble()));
}

void SearchController::loadStatus()
{
    if (!m_supported) return;
    m_rpc(QStringLiteral("search.status"), {}, [this](const RpcResult &r) {
        if (!r.ok) return;
        takeStatus(r.result.toObject());
        if (!indexing() && m_status.value("conversations").toInt() > 0) m_filled = true;
    });
}

void SearchController::indexChanged(const QJsonObject &status)
{
    const bool ended = indexing() && !status.value("indexing").toBool();
    takeStatus(status);
    if (!ended) return;
    const bool first = !m_filled; // the first fill, or a rebuild
    loadStatus();
    m_filled = true;
    if (!first) return;
    if (m_listShown) rerun();
    else m_stale = true;
}

void SearchController::rerun()
{
    m_stale = false;
    if (m_words.trimmed().isEmpty() || m_pause.isActive()) return;
    ++m_asked;
    run(0);
}

void SearchController::setListShown(bool shown)
{
    m_listShown = shown;
    if (shown && m_stale) rerun();
}

void SearchController::rebuild()
{
    m_rpc(QStringLiteral("search.rebuild"), {}, [this](const RpcResult &r) {
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        takeStatus(r.result.toObject());
        m_filled = false; // searched again when it is built
    });
}

// ---- the conversation that is read ----

QVariantMap SearchController::conversation() const
{
    if (m_view.isEmpty()) return {{"open", false}};
    const QString title = m_view.value("title").toString();
    return {{"open", true}, {"key", m_view.value("key").toString()}, {"title", title}, {"rtl", title.isRightToLeft()},
            {"agent", agentName(m_view.value("agent").toString())},
            {"about", joined({agentName(m_view.value("agent").toString()), m_view.value("folder").toString()})},
            {"gone", m_view.value("gone").toBool()}, {"folderExists", m_view.value("folder_exists").toBool()},
            {"folder", m_view.value("folder").toString()}, {"sessionId", m_view.value("session_id").toString()},
            {"earlier", m_view.value("earlier").toBool()}, {"later", m_view.value("later").toBool()}};
}

QJsonObject SearchController::conversationQuery(const QString &key) const
{
    QJsonObject params{{"key", key}, {"words", m_words.trimmed()}, {"count", kPage}};
    if (m_inOutput) params.insert("in_output", true);
    return params;
}

void SearchController::read(const QString &key, int at)
{
    QJsonObject params = conversationQuery(key);
    params.insert("around", at);
    m_problem.clear();
    m_jumping = true;
    emit changed();
    m_rpc(QStringLiteral("search.conversation"), params, [this, at, opened = ++m_opened](const RpcResult &r) {
        if (opened != m_opened) return;
        m_paging = m_jumping = false;
        if (!r.ok) {
            m_problem = r.errorMessage;
            m_match = m_onScreen;
            emit matchChanged();
            emit changed();
            return;
        }
        m_view = r.result.toObject();
        m_messages.reset(objects(m_view.value("messages")));
        m_view.remove("messages");
        m_matches.clear();
        for (const auto &value : m_view.value("matches").toArray()) m_matches << value.toInt();
        m_match = -1;
        for (int i = 0; i < m_matches.size() && m_match < 0; ++i)
            if (m_matches[i] >= at) m_match = i;
        if (m_match < 0) m_match = int(m_matches.size()) - 1;
        m_onScreen = m_match;
        emit conversationChanged();
        emit matchChanged();
        emit changed();
        emit scrollTo(std::max(0, m_messages.rowOf(current() >= 0 ? current() : at)));
    });
}

void SearchController::closeConversation()
{
    ++m_opened;
    m_view = {};
    m_messages.reset({});
    m_matches.clear();
    m_match = m_onScreen = -1;
    m_problem.clear();
    m_paging = m_jumping = false;
    emit conversationChanged();
    emit matchChanged();
    emit changed();
}

void SearchController::step(int by)
{
    const int next = m_match + by;
    if (m_view.isEmpty() || next < 0 || next >= m_matches.size()) return;
    m_match = next;
    emit matchChanged();
    const int row = m_messages.rowOf(current());
    if (row < 0) return read(m_view.value("key").toString(), current());
    // The last choice wins: a match still being read for an earlier one is not gone to.
    if (m_jumping) {
        ++m_opened;
        m_jumping = m_paging = false;
    }
    m_onScreen = m_match;
    emit scrollTo(row);
}

void SearchController::page(bool before)
{
    if (m_view.isEmpty() || m_paging) return;
    const int edge = before ? m_messages.firstNumber() : m_messages.lastNumber();
    if (edge < 0) return;
    QJsonObject params = conversationQuery(m_view.value("key").toString());
    // Around the first message: `from` counts hidden messages too, and could give nothing new.
    if (before) params.insert("around", edge);
    else params.insert("from", edge + 1);
    m_paging = true;
    m_rpc(QStringLiteral("search.conversation"), params, [this, before, opened = m_opened](const RpcResult &r) {
        if (opened != m_opened) return;
        m_paging = false;
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        const QJsonObject view = r.result.toObject();
        QList<QJsonObject> rows = objects(view.value("messages"));
        const int first = m_messages.firstNumber(), last = m_messages.lastNumber();
        rows.removeIf([&](const QJsonObject &m) { const int n = m.value("n").toInt(); return before ? n >= first : n <= last; });
        if (before) m_messages.prepend(rows);
        else m_messages.append(rows);
        m_view.insert(before ? "earlier" : "later", view.value(before ? "earlier" : "later"));
        emit conversationChanged();
    });
}

void SearchController::earlier() { page(true); }
void SearchController::later() { page(false); }

void SearchController::continueFrom(const QString &key, const QString &folder)
{
    if (m_continuing) return; // a click sends once
    m_continuing = true;
    m_problem.clear();
    emit changed();
    QJsonObject params{{"key", key}};
    if (!folder.isEmpty()) params.insert("folder", folder);
    m_rpc(QStringLiteral("search.continue"), params, [this, key](const RpcResult &r) {
        m_continuing = false;
        if (r.ok) {
            // From now on the agent that has it is offered.
            const QString session = r.result.toObject().value("id").toString();
            for (QJsonObject &hit : m_hits)
                if (hit.value("key").toString() == key) hit.insert("session_id", session);
            if (m_view.value("key").toString() == key) m_view.insert("session_id", session);
            emit resultsChanged();
            emit conversationChanged();
            emit changed();
            return;
        }
        const QString why = r.sent ? QStringLiteral("No answer arrived. Look at the agents before you try again.") : r.errorMessage;
        // An agent may have it by now: what is read again then offers to open it.
        if (m_view.value("key").toString() == key) {
            read(key, std::max(0, m_messages.firstNumber()));
            m_problem = why;
        } else {
            queryChanged_();
            m_problem = why;
        }
        emit changed();
    });
}

} // namespace sy
