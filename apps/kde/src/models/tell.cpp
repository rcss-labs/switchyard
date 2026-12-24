#include "models/tell.h"

#include <QJsonArray>
#include <QJsonObject>

#include "client/wire.h"
#include "models/question.h" // stepsFromJson
#include "models/questionscontroller.h"

namespace sy {

TellController::TellController(RpcFunction rpc, QuestionsController *terminals, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_terminals(terminals) {}

void TellController::bump()
{
    ++m_revision;
    emit changed();
}

QString TellController::text(const QString &key, const QString &prefill) const
{
    const auto typed = m_drafts.constFind(key);
    if (typed != m_drafts.constEnd()) return *typed;
    return m_sent.contains(key) ? QString() : prefill;
}

void TellController::setText(const QString &key, const QString &text, const QString &prefill)
{
    if (text == this->text(key, prefill)) return;
    // What equals the proposed text is not the owner's: it may still change with its facts.
    if (text == prefill && !m_sent.contains(key)) m_drafts.remove(key);
    else m_drafts.insert(key, text);
    m_problems.remove(key);
    bump();
}

void TellController::send(const QString &session, const QString &key, const QString &prefill)
{
    const QString words = text(key, prefill);
    if (m_busy.contains(key) || words.trimmed().isEmpty()) return;
    m_problems.remove(key);
    if (m_terminals->lineStands(session)) {
        m_problems.insert(key, QuestionsController::lineStandsText());
        bump();
        return;
    }
    const quint64 seen = m_terminals->inputsOf(session);
    const quint64 terminal = m_terminals->reserve(session);
    if (terminal == 0) {
        m_problems.insert(key, m_terminals->canType(session) ? QStringLiteral("Something else is being typed into this terminal. Nothing was sent.")
                                                             : QStringLiteral("This agent's terminal is not open in this app. Nothing was sent."));
        bump();
        return;
    }
    m_busy.insert(key);
    bump();
    auto finish = [this, key, words](const QString &problem) {
        m_busy.remove(key);
        if (!problem.isEmpty()) {
            m_problems.insert(key, problem);
        } else {
            if (m_drafts.value(key) == words) m_drafts.remove(key);
            m_sent.insert(key);
        }
        bump();
    };
    m_rpc(QString::fromLatin1(method::SessionsTell), {{"id", session}, {"text", words}}, [this, session, terminal, seen, finish](const RpcResult &r) {
        const auto steps = r.ok ? stepsFromJson(r.result.toObject().value("type").toArray()) : std::nullopt;
        if (steps) {
            m_terminals->typeMessage(session, terminal, *steps, seen, finish);
            return;
        }
        m_terminals->typeSteps(session, terminal, {}, [](const QString &) {}); // gives the terminal back
        finish(r.ok ? QStringLiteral("This app does not know how to type it. Nothing was sent.") : r.errorMessage);
    });
}

void TellController::forget(const QString &key)
{
    const bool had = m_drafts.remove(key) + m_problems.remove(key) + (m_sent.remove(key) ? 1 : 0) > 0;
    if (had) bump();
}

void TellController::tidy(const QString &prefix)
{
    bool had = false;
    for (const QString &key : m_problems.keys())
        if (key.startsWith(prefix)) had = m_problems.remove(key) > 0;
    for (const QString &key : QStringList(m_sent.cbegin(), m_sent.cend()))
        if (key.startsWith(prefix)) had = m_sent.remove(key);
    for (const QString &key : m_drafts.keys())
        if (key.startsWith(prefix) && m_drafts.value(key).trimmed().isEmpty()) had = m_drafts.remove(key) > 0;
    if (had) bump();
}

void TellController::forgetReceiver(const QString &session)
{
    const QString end = ':' + session;
    QStringList gone;
    for (const QString &key : m_drafts.keys() + m_problems.keys() + QStringList(m_sent.cbegin(), m_sent.cend()))
        if (key.endsWith(end)) gone << key;
    for (const QString &key : std::as_const(gone)) forget(key);
}

QStringList TellController::unsent(const QString &session) const
{
    const QString end = ':' + session;
    QStringList out;
    for (auto it = m_drafts.cbegin(); it != m_drafts.cend(); ++it)
        if (it.key().endsWith(end) && !it.value().trimmed().isEmpty()) out << it.key();
    out.sort();
    return out;
}

bool TellController::hasTyped() const
{
    return std::any_of(m_drafts.cbegin(), m_drafts.cend(), [](const QString &t) { return !t.trimmed().isEmpty(); });
}

} // namespace sy
