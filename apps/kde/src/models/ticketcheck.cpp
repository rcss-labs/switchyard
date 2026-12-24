#include "models/ticketcheck.h"

#include <QDateTime>
#include <QJsonArray>
#include <QLocale>

#include "client/wire.h"
#include "models/inboxreader.h"

namespace sy {

TicketCheckController::TicketCheckController(RpcFunction rpc, InboxReader *reader, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_reader(reader)
{
    connect(reader, &InboxReader::itemChanged, this, &TicketCheckController::look);
}

void TicketCheckController::setSupported(bool on)
{
    m_supported = on;
    m_looked.clear(); // a new connection: what is shown is asked about again
    if (on) look();
    emit changed();
}

void TicketCheckController::settingChanged(bool on)
{
    if (on == m_on) return;
    m_on = on;
    m_checks.clear();
    m_looked.clear();
    look();
    emit changed();
}

void TicketCheckController::look()
{
    const QVariantMap item = m_reader->item();
    const QString id = item.value("id").toString();
    const bool switched = id != m_id;
    m_id = id;
    if (switched) emit changed();
    if (!m_supported || id.isEmpty() || m_reader->unopened() || m_reader->loading()) return;
    const QString source = item.value("source").toString();
    if (source == "slack" && item.value("digestState").toString() != "ready") return;
    if (source != "jira" && source != "github" && source != "slack") return;
    const QString state = item.value("updatedAt").toString() + '|' + item.value("digestState").toString();
    if (m_looked.value(id) == state) return;
    m_looked.insert(id, state);
    request(id, false);
}

void TicketCheckController::request(const QString &item, bool refresh)
{
    QJsonObject params{{"id", item}};
    if (refresh) params.insert("refresh", true);
    const int before = m_events.value(item);
    m_rpc(QStringLiteral("inbox.ready"), params, [this, item, before](const RpcResult &r) {
        if (!r.ok || m_events.value(item) != before) return;
        m_checks.insert(item, r.result.toObject());
        emit changed();
    });
}

void TicketCheckController::take(const QJsonObject &check)
{
    const QString item = check.value("item_id").toString();
    if (item.isEmpty()) return;
    ++m_events[item];
    // Another question is another matter: what did not work for the one before is no longer said.
    if (check.value("question") != m_checks.value(item).value("question")) m_errors.remove(item);
    m_checks.insert(item, check);
    emit changed();
}

void TicketCheckController::again()
{
    if (!m_supported || m_id.isEmpty()) return;
    m_errors.remove(m_id);
    request(m_id, true);
}

void TicketCheckController::setText(const QString &item, const QString &text)
{
    const QString shown = m_texts.value(item, m_checks.value(item).value("question").toString());
    if (item.isEmpty() || text == shown) return;
    m_texts.insert(item, text);
    m_errors.remove(item);
    emit changed();
}

void TicketCheckController::ask()
{
    const QString item = m_id;
    const QVariantMap now = card();
    const QString text = now.value("text").toString();
    if (!now.value("canAsk").toBool() || text.trimmed().isEmpty()) return;
    const QString action = m_checks.value(item).value("ask").toObject().value("action").toString();
    m_sending.insert(item);
    m_errors.remove(item);
    emit changed();
    m_rpc(QStringLiteral("inbox.act"), {{"id", item}, {"action", action}, {"value", text}, {"asks", true}}, [this, item](const RpcResult &r) {
        m_sending.remove(item);
        if (!r.ok) {
            m_errors.insert(item, r.sent ? QStringLiteral("Not sure whether it was posted. Look at the ticket before you ask again.") : r.errorMessage);
            if (r.sent) m_reader->reread(item);
        } else {
            QJsonObject check = m_checks.value(item);
            if (check.value("asked_at").toString().isEmpty()) check.insert("asked_at", QDateTime::currentDateTimeUtc().toString(Qt::ISODate));
            m_checks.insert(item, check);
            m_texts.remove(item);
            m_reader->took(r.result.toObject());
        }
        emit changed();
    });
}

bool TicketCheckController::hasUnsaved() const
{
    for (auto text = m_texts.constBegin(); text != m_texts.constEnd(); ++text) {
        const QJsonObject check = m_checks.value(text.key());
        if (check.value("state").toString() == "ready" && check.value("asked_at").toString().isEmpty() && !m_sending.contains(text.key())
            && !check.value("ask").toObject().value("action").toString().isEmpty() && !text->trimmed().isEmpty()
            && *text != check.value("question").toString())
            return true;
    }
    return false;
}

QVariantMap TicketCheckController::card() const
{
    const QJsonObject check = m_checks.value(m_id);
    const QString state = check.value("state").toString();
    if (!m_supported || m_id.isEmpty() || state.isEmpty() || state == "off") return {};
    const QStringList missing = check.value("missing").toVariant().toStringList();
    const QJsonObject ask = check.value("ask").toObject();
    const QString asked = check.value("asked_at").toString(), question = check.value("question").toString();
    const bool sending = m_sending.contains(m_id);
    const QString headline = state == "working" ? QStringLiteral("Checking\u2026")
        : state == "failed" ? QStringLiteral("Not checked")
        : missing.isEmpty() ? QStringLiteral("Ready")
        : missing.size() == 1 ? QStringLiteral("1 thing missing") : QStringLiteral("%1 things missing").arg(missing.size());
    const QDateTime when = QDateTime::fromString(asked, Qt::ISODateWithMs);
    return {{"item", m_id}, {"state", state}, {"headline", headline}, {"found", check.value("found").toVariant().toStringList()},
            {"missing", missing}, {"whom", ask.value("whom").toString()}, {"question", question},
            {"text", m_texts.value(m_id, question)}, {"blocked", ask.value("blocked").toString()},
            {"canAsk", state == "ready" && asked.isEmpty() && !sending && !ask.value("action").toString().isEmpty()},
            {"sending", sending}, {"askedAt", when.isValid() ? QLocale(QLocale::English).toString(when.toLocalTime().date(), QStringLiteral("d MMM yyyy")) : asked},
            {"problem", check.value("problem").toString()}, {"error", m_errors.value(m_id)}};
}

} // namespace sy
