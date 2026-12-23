#include "models/itemactions.h"

#include <QJsonArray>
#include <QPointer>
#include <QTimer>

#include "models/inboxreader.h"
#include "models/noticeplan.h"

namespace sy {

namespace {
// Core gives up sooner and says so; this is for a Core that says nothing.
constexpr int kLimit = 90000;
const QString kLook = QStringLiteral(" Look at the item before you try again.");
} // namespace

ItemActions::ItemActions(RpcFunction rpc, InboxReader *reader, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)), m_reader(reader) {}

bool ItemActions::hasDrafts() const
{
    return std::any_of(m_drafts.begin(), m_drafts.end(), [](const QString &text) { return !text.trimmed().isEmpty(); });
}

void ItemActions::setDraft(const QString &item, const QString &text)
{
    if (m_drafts.value(item) == text) return;
    if (text.isEmpty()) m_drafts.remove(item);
    else m_drafts.insert(item, text);
    bump();
}

void ItemActions::dismissError(const QString &item)
{
    if (m_errors.remove(item)) bump();
}

void ItemActions::act(const QString &item, const QString &action, const QString &value)
{
    // One change of an item at a time: the second click of a double click sends nothing.
    if (item.isEmpty() || m_busy.contains(item)) return;
    const QString input = m_reader->inputOf(item, action);
    const bool typed = input == QLatin1String("text") || input == QLatin1String("optional_text");
    const QString draft = m_drafts.value(item);
    if (typed && m_drafting.contains(item)) return; // the text is still being written
    if (input.isEmpty() || (input == QLatin1String("text") && draft.trimmed().isEmpty())) return;
    QJsonObject params{{"id", item}, {"action", action}};
    if (typed && !draft.trimmed().isEmpty()) params.insert("value", draft);
    else if (input == QLatin1String("choice") || input == QLatin1String("person")) params.insert("value", value);

    m_busy.insert(item, action);
    m_errors.remove(item);
    bump();
    // After an unclear answer the item is read again; the change is never sent again by itself.
    auto failed = [this, item](const QString &sentence) {
        m_busy.remove(item);
        m_errors.insert(item, sentence);
        bump();
        m_reader->reread(item);
    };
    auto *limit = new QTimer(this);
    limit->setSingleShot(true);
    auto waiting = std::make_shared<bool>(true);
    connect(limit, &QTimer::timeout, this, [limit, waiting, failed] {
        limit->deleteLater();
        *waiting = false;
        failed(QStringLiteral("Switchyard Core did not answer in time.") + kLook);
    });
    limit->start(kLimit);
    m_rpc(QStringLiteral("inbox.act"), params, [this, item, typed, draft, failed, waiting, limit = QPointer<QTimer>(limit)](const RpcResult &r) {
        if (!*waiting) return;
        *waiting = false;
        if (limit) { limit->stop(); limit->deleteLater(); }
        if (!r.ok) return failed(r.sent ? QStringLiteral("The connection to Switchyard Core was lost.") + kLook : r.errorMessage);
        m_busy.remove(item);
        // Only what arrived is taken out of the field.
        if (typed && m_drafts.value(item) == draft) m_drafts.remove(item);
        m_reader->took(r.result.toObject());
        bump();
    });
}

void ItemActions::draftComment(const QString &item)
{
    if (item.isEmpty() || m_drafting.contains(item) || m_busy.contains(item)) return;
    m_drafting.insert(item);
    m_errors.remove(item);
    bump();
    m_rpc(QStringLiteral("inbox.draft_comment"), {{"id", item}}, [this, item](const RpcResult &r) {
        m_drafting.remove(item);
        if (!r.ok) {
            m_errors.insert(item, "No draft was written. " + r.errorMessage);
        } else if (const QString text = r.result.toObject().value("text").toString(); !text.isEmpty()) {
            // Never in the place of what was typed.
            const QString typed = m_drafts.value(item);
            m_drafts.insert(item, typed.trimmed().isEmpty() ? text : typed + QStringLiteral("\n\n") + text);
        }
        bump();
    });
}

void ItemActions::searchPeople(const QString &item, const QString &query)
{
    const int search = ++m_search;
    if (!m_people.isEmpty() || !m_peopleError.isEmpty()) {
        m_people.clear();
        m_peopleError.clear();
        emit peopleChanged();
    }
    if (query.trimmed().isEmpty()) return;
    m_rpc(QStringLiteral("inbox.people"), {{"id", item}, {"query", query.trimmed()}}, [this, search](const RpcResult &r) {
        if (search != m_search) return; // an answer for what was typed before
        if (!r.ok) {
            m_peopleError = "Could not search. " + r.errorMessage;
            emit peopleChanged();
            return;
        }
        m_people.clear();
        for (const auto &value : r.result.toArray()) {
            const QJsonObject one = value.toObject();
            m_people << QVariantMap{{"id", one.value("id").toString()}, {"name", buttonLabel(one.value("name").toString())}};
        }
        emit peopleChanged();
    });
}

} // namespace sy
