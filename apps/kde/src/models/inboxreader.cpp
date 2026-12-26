#include "inboxreader.h"

#include <QJsonArray>
#include <QTimer>

#include "markdownblocks.h"
#include "noticeplan.h"

namespace sy {

QVariant InboxBlocks::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size() || role != Qt::UserRole + 1) return {};
    return m_rows.at(index.row());
}

QHash<int, QByteArray> InboxBlocks::roleNames() const { return {{Qt::UserRole + 1, "row"}}; }

void InboxBlocks::setRows(const QVariantList &rows)
{
    m_target = rows;
    emit hiddenChanged();
    more();
}

void InboxBlocks::showMore()
{
    m_limit += kPart;
    emit hiddenChanged();
    more();
}

void InboxBlocks::more()
{
    constexpr int kBatch = 60;
    apply(m_target.mid(0, qMin(qsizetype(m_limit), m_rows.size() + kBatch)));
    if (m_rows.size() >= qMin(qsizetype(m_limit), m_target.size()) || m_waiting) return;
    m_waiting = true;
    QTimer::singleShot(0, this, [this] {
        m_waiting = false;
        more();
    });
}

void InboxBlocks::apply(const QVariantList &rows)
{
    const int old = int(m_rows.size()), now = int(rows.size());
    int head = 0, tail = 0;
    while (head < old && head < now && m_rows.at(head) == rows.at(head)) ++head;
    while (tail < old - head && tail < now - head && m_rows.at(old - 1 - tail) == rows.at(now - 1 - tail)) ++tail;
    const int gone = old - head - tail, come = now - head - tail, replaced = qMin(gone, come);
    for (int i = head; i < head + replaced; ++i) m_rows[i] = rows.at(i);
    if (replaced > 0) emit dataChanged(index(head), index(head + replaced - 1));
    const int at = head + replaced;
    if (gone > replaced) {
        beginRemoveRows({}, at, at + gone - replaced - 1);
        m_rows.remove(at, gone - replaced);
        endRemoveRows();
    } else if (come > replaced) {
        beginInsertRows({}, at, at + come - replaced - 1);
        for (int i = at; i < head + come; ++i) m_rows.insert(i, rows.at(i));
        endInsertRows();
    }
}

namespace {

/// What of an item in the list says that what was read of it is out of date. Seeing it is no such change.
QString stampOf(const SourceItem &item)
{
    const QJsonObject digest = item.detail.value("digest").toObject();
    return QStringList{item.updatedAt.toString(Qt::ISODateWithMs), item.title, item.status,
                       digest.value("state").toString(), digest.value("problem").toString()}.join(QChar(0x1f));
}

QVariantMap chipOf(const QJsonValue &value) { return value.toObject().toVariantMap(); }

/// The actions this app can ask for; one with an input it does not know is left out.
QVariantList actionsOf(const QJsonObject &detail)
{
    static const QStringList inputs{"none", "text", "optional_text", "choice", "person"};
    QVariantList out;
    for (const auto &value : detail.value("actions").toArray()) {
        const QJsonObject action = value.toObject();
        if (!inputs.contains(action.value("input").toString())) continue;
        QVariantMap one = action.toVariantMap();
        one.insert("label", buttonLabel(action.value("label").toString()));
        QVariantList options;
        for (const auto &o : action.value("options").toArray()) {
            QVariantMap option = o.toObject().toVariantMap();
            option.insert("label", buttonLabel(o.toObject().value("label").toString()));
            options << option;
        }
        one.insert("options", options);
        one.insert("blocked", action.value("blocked").toString());
        out << one;
    }
    return out;
}

} // namespace

InboxReader::InboxReader(RpcFunction rpc, InboxModel *inbox, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)), m_inbox(inbox)
{
    connect(m_inbox, &QAbstractItemModel::modelReset, this, &InboxReader::listRead);
    connect(m_inbox, &QAbstractItemModel::dataChanged, this, &InboxReader::refresh);
    m_dwell.setSingleShot(true);
    m_dwell.setInterval(1500);
    connect(&m_dwell, &QTimer::timeout, this, [this] {
        m_chosen = true; // looked at, so it is read as a chosen one
        read(m_id);
    });
}

/// A list read anew may say that the shown item changed; an upsert is only the answer to what was asked.
void InboxReader::listRead()
{
    readAgainIfChanged();
    refresh();
}

/// From the start: what was on screen before does not count.
void InboxReader::startDwell()
{
    const auto item = m_inbox->find(m_id);
    if (!m_chosen && m_onScreen && m_windowShown && item && !item->seen && !m_read.contains(m_id)) m_dwell.start();
    else m_dwell.stop();
}

bool InboxReader::unopened() const
{
    if (!m_supported || loading() || m_read.contains(m_id) || m_errors.contains(m_id)) return false;
    const auto item = m_inbox->find(m_id);
    return item && !item->seen;
}

void InboxReader::show(const QString &id)
{
    if (id == m_id) return refresh();
    m_id = id;
    m_chosen = false;
    m_parsed.clear();
    m_toggled.clear();
    refresh();
    const auto item = m_inbox->find(id);
    if (item && item->seen && !m_read.contains(id)) read(id);
    startDwell();
}

void InboxReader::open(const QString &id)
{
    if (id != m_id) {
        m_id = id;
        m_parsed.clear();
        m_toggled.clear();
    }
    m_chosen = true;
    m_dwell.stop();
    refresh();
    read(id);
}

void InboxReader::read(const QString &id)
{
    const auto item = m_inbox->find(id);
    if (!item) return;
    // Reading marks the item seen and Core then forgets what had changed: the owner keeps seeing it.
    if (!item->changes.isEmpty()) m_changes.insert(id, item->changes);
    else if (!item->seen) m_changes.remove(id);
    const auto markSeen = [this](const QString &id) {
        const auto item = m_inbox->find(id);
        if (!item || item->seen) return;
        m_rpc(QLatin1String(method::InboxMarkSeen), {{"id", id}}, [this](const RpcResult &r) {
            if (!r.ok) emit failed(r.errorMessage);
        });
    };
    if (!m_supported) return markSeen(id);
    const int request = ++m_requests[id];
    m_loading.insert(id);
    m_errors.remove(id);
    m_listStamps.insert(id, stampOf(*item));
    emit itemChanged();
    m_rpc(QLatin1String(method::InboxOpen), {{"id", id}}, [this, id, request, markSeen](const RpcResult &r) {
        // A later request for this item has the newer answer.
        if (m_requests.value(id) != request) return;
        m_loading.remove(id);
        if (r.ok) {
            const QString error = r.result.toObject().value("detail_error").toString();
            if (!error.isEmpty()) m_errors.insert(id, error);
            if (const auto answer = SourceItem::fromJson(r.result.toObject())) keep(*answer);
        } else if (r.errorCode == error_code::MethodNotFound) {
            m_supported = false;
            markSeen(id);
        } else {
            m_errors.insert(id, r.errorMessage);
        }
        refresh();
    });
}

/// Keeps what an answer says about one item. A short answer does not throw away the sections read before.
void InboxReader::keep(const SourceItem &answer)
{
    m_answerStamps.insert(answer.id, stampOf(answer));
    QJsonObject detail = answer.detail;
    const QJsonObject before = m_read.value(answer.id);
    if (detail.value("sections").toArray().isEmpty() && !before.value("sections").toArray().isEmpty()) {
        QJsonObject merged = before;
        // What can be done is as the newest answer says.
        if (detail.contains("actions")) merged.insert("actions", detail.value("actions"));
        if (detail.contains("digest")) merged.insert("digest", detail.value("digest"));
        detail = merged;
    }
    m_read.insert(answer.id, detail);
}

void InboxReader::readAgainIfChanged()
{
    const auto item = m_inbox->find(m_id);
    if (!item || !m_read.contains(m_id)) return;
    const QString stamp = stampOf(*item);
    if (stamp == m_listStamps.value(m_id) || stamp == m_answerStamps.value(m_id)) return;
    // Reading an unseen item marks it seen: only for one the owner chose, and only while it is on screen.
    if (m_onScreen && (m_chosen || item->seen)) read(m_id);
    else m_read.remove(m_id);
}

QString InboxReader::inputOf(const QString &id, const QString &action) const
{
    for (const auto &value : actionsOf(m_read.value(id)))
        if (value.toMap().value("id").toString() == action) return value.toMap().value("input").toString();
    return {};
}

void InboxReader::took(const QJsonObject &answer)
{
    const auto item = SourceItem::fromJson(answer);
    if (!item) return;
    // Read after the change, so it stands for what was read before, sections and all.
    if (!item->detail.isEmpty()) m_read.insert(item->id, item->detail);
    m_answerStamps.insert(item->id, stampOf(*item));
    const QString error = answer.value("detail_error").toString();
    if (error.isEmpty()) m_errors.remove(item->id);
    else {
        m_errors.insert(item->id, error);
        // Changed, but its source did not say how it stands now: asked once more a little later.
        QTimer::singleShot(3000, this, [this, id = item->id] { read(id); });
    }
    refresh();
}

void InboxReader::retrySummary()
{
    const QString id = m_id;
    if (id.isEmpty()) return;
    const QJsonObject before = m_read.value(id);
    QJsonObject working = before.isEmpty() ? m_inbox->find(id).value_or(SourceItem{}).detail : before;
    working.insert("digest", QJsonObject{{"state", "working"}});
    m_read.insert(id, working);
    m_errors.remove(id);
    refresh();
    m_rpc(QLatin1String(method::InboxDigest), {{"id", id}}, [this, id, before](const RpcResult &r) {
        if (!r.ok) {
            m_errors.insert(id, r.errorMessage);
            if (before.isEmpty()) m_read.remove(id);
            else m_read.insert(id, before);
        } else if (const auto answer = SourceItem::fromJson(r.result.toObject())) {
            keep(*answer);
        }
        refresh();
    });
}

void InboxReader::toggle(const QString &section)
{
    if (!m_toggled.remove(section)) m_toggled.insert(section);
    refresh();
}

void InboxReader::setOnScreen(bool onScreen)
{
    if (onScreen == m_onScreen) return;
    m_onScreen = onScreen;
    // A change that came while nobody looked dropped what was read: without it there are no actions and no comment.
    const auto item = m_inbox->find(m_id);
    if (onScreen && item && item->seen && !m_read.contains(m_id) && !m_loading.contains(m_id) && !m_errors.contains(m_id)) read(m_id);
    startDwell();
}

void InboxReader::setWindowShown(bool shown)
{
    if (shown == m_windowShown) return;
    m_windowShown = shown;
    startDwell();
}

void InboxReader::refresh()
{
    if (m_id != m_drawn) {
        m_drawn = m_id;
        m_blocks.startOver();
    }
    const auto item = m_inbox->find(m_id);
    if (!item) {
        m_item.clear();
        m_blocks.setRows({});
        emit itemChanged();
        return;
    }
    const QJsonObject detail = m_read.contains(m_id) ? m_read.value(m_id) : item->detail;
    const QJsonObject digest = detail.value("digest").toObject();
    QVariantList chips, facts;
    for (const auto &chip : detail.value("chips").toArray()) chips << chipOf(chip);
    // A Core that lays nothing out still says where the item stands.
    if (chips.isEmpty() && !item->status.isEmpty() && item->source != SourceKind::Slack && item->source != SourceKind::Aws)
        chips << QVariantMap{{"text", item->status}, {"tone", "neutral"}};
    for (const auto &fact : detail.value("facts").toArray()) facts << fact.toObject().toVariantMap();
    m_item = {{"id", item->id}, {"source", toWire(item->source)}, {"externalId", item->externalId}, {"url", item->url},
              {"readableId", shortId(item->source, item->externalId)},
              {"title", item->title}, {"body", item->body}, {"status", item->status}, {"seen", item->seen},
              {"dismissed", item->dismissed}, {"sessionId", item->sessionId}, {"updatedAt", item->updatedAt},
              {"changes", item->changes.isEmpty() ? m_changes.value(m_id) : item->changes},
              {"typeLabel", detail.value("type_label").toString()}, {"subtitle", detail.value("subtitle").toString()},
              {"chips", chips}, {"facts", facts}, {"actions", actionsOf(detail)}, {"digestState", digest.value("state").toString()},
              {"digestProblem", digest.value("problem").toString()}};
    m_blocks.setRows(rows(detail, item->body));
    emit itemChanged();
}

QVariantList InboxReader::markdown(const QString &text)
{
    auto found = m_parsed.constFind(text);
    if (found == m_parsed.constEnd()) found = m_parsed.insert(text, markdownBlocks(text));
    return *found;
}

QVariantList InboxReader::rows(const QJsonObject &detail, const QString &body)
{
    QVariantList out;
    const QJsonArray sections = detail.value("sections").toArray();
    // Not laid out (yet, or by an older Core): the text of the list.
    if (sections.isEmpty()) {
        out = markdown(body);
        if (out.isEmpty()) out << QVariantMap{{"kind", "note"}, {"text", "No more text."}};
        return out;
    }
    for (const auto &value : sections) {
        const QJsonObject section = value.toObject();
        const QString title = section.value("title").toString();
        const bool open = section.value("collapsed").toBool() == m_toggled.contains(title);
        out << QVariantMap{{"kind", "section"}, {"title", title}, {"count", section.value("count").toString()},
                           {"open", open}, {"first", out.isEmpty()}};
        if (!open) continue;
        QVariantList text = markdown(section.value("markdown").toString());
        if (!text.isEmpty()) { // room below the section's line
            QVariantMap head = text.first().toMap();
            head.insert("gap", 2);
            text.first() = head;
        }
        out << text;
        const QJsonArray links = section.value("links").toArray();
        for (int i = 0; i < links.size(); ++i) {
            const QJsonObject link = links.at(i).toObject();
            const QString url = link.value("url").toString();
            out << QVariantMap{{"kind", "link"}, {"key", link.value("key").toString()}, {"title", link.value("title").toString()},
                               {"chip", chipOf(link.value("chip"))}, {"url", url}, {"attachmentId", link.value("attachment_id").toString()}, {"first", i == 0}, {"last", i + 1 == links.size()}};
        }
        const QJsonArray comments = section.value("comments").toArray();
        for (int i = 0; i < comments.size(); ++i) {
            const QJsonObject comment = comments.at(i).toObject();
            const bool marked = comment.value("marked").toBool();
            const QVariantList words = markdown(comment.value("markdown").toString());
            out << QVariantMap{{"kind", "comment"}, {"author", comment.value("author").toString()},
                               {"at", QDateTime::fromString(comment.value("at").toString(), Qt::ISODateWithMs)},
                               {"place", comment.value("place").toString()}, {"chip", chipOf(comment.value("chip"))},
                               {"marked", marked}, {"first", i == 0}, {"bare", words.isEmpty()}};
            for (int w = 0; w < words.size(); ++w) {
                QVariantMap block = words.at(w).toMap();
                if (w == 0) block.insert("gap", 2);
                block.insert("marked", marked);
                block.insert("end", w + 1 == words.size());
                out << block;
            }
        }
        if (const QString note = section.value("note").toString(); !note.isEmpty()) out << QVariantMap{{"kind", "note"}, {"text", note}};
    }
    return out;
}

} // namespace sy
