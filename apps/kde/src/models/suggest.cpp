#include "suggest.h"

#include <QFileInfo>

namespace sy {

namespace {
constexpr int kReasonLimit = 200;
QString oneLine(QString text)
{
    text = text.simplified(); // a reason is one line, whatever Core sent
    return text.size() > kReasonLimit ? text.left(kReasonLimit - 1) + QChar(0x2026) : text;
}
QString folderName(const QString &path)
{
    const QString name = QFileInfo(path).fileName();
    return name.isEmpty() ? path : name;
}
} // namespace

WorkspaceSuggestController::WorkspaceSuggestController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc))
{
    m_pause.setSingleShot(true);
    m_pause.setInterval(1500);
    connect(&m_pause, &QTimer::timeout, this, [this] {
        ask(QJsonObject{{"text", m_text}, {"agent", m_agent}}, m_generation);
    });
}

QVariantList WorkspaceSuggestController::also() const
{
    QVariantList out;
    for (const auto &o : m_also) out << QVariantMap{{"path", o.path}, {"name", o.name}, {"checked", o.checked}};
    return out;
}

QVariantList WorkspaceSuggestController::added() const
{
    QVariantList out;
    for (const auto &o : m_added) out << QVariantMap{{"path", o.path}, {"name", o.name}};
    return out;
}

void WorkspaceSuggestController::clearAnswer()
{
    m_reason.clear();
    m_hint.clear();
    m_problem.clear();
    m_also.clear();
    m_looking = false;
}

void WorkspaceSuggestController::reset()
{
    ++m_generation;
    m_pause.stop();
    m_chosen = false;
    m_text.clear();
    m_itemId.clear();
    m_added.clear();
    clearAnswer();
    emit changed();
}

void WorkspaceSuggestController::ownerChose()
{
    if (m_chosen) return;
    // What is on its way no longer counts, and the reason given for the old field no longer fits it. The other
    // repositories stay: ticks the owner made are theirs.
    m_chosen = true;
    ++m_generation;
    m_pause.stop();
    m_looking = false;
    m_reason.clear();
    m_hint.clear();
    m_problem.clear();
    emit changed();
}

void WorkspaceSuggestController::startForItem(const QString &itemId, const QString &agent)
{
    reset();
    m_itemId = itemId;
    m_agent = agent;
    if (m_enabled) ask(QJsonObject{{"source_item_id", itemId}, {"agent", agent}}, m_generation);
}

void WorkspaceSuggestController::setEnabled(bool enabled)
{
    if (enabled == m_enabled) return;
    m_enabled = enabled;
    ++m_generation; // what is on its way no longer counts
    m_pause.stop();
    clearAnswer();
    emit changed();
    if (!m_enabled || m_chosen) return;
    if (!m_itemId.isEmpty()) ask(QJsonObject{{"source_item_id", m_itemId}, {"agent", m_agent}}, m_generation);
    else if (m_text.size() >= kMinimumCharacters) m_pause.start();
}

void WorkspaceSuggestController::textEdited(const QString &text, const QString &agent)
{
    if (m_chosen) return;
    ++m_generation; // an answer for the text before this one is dropped
    m_pause.stop();
    m_text = text.trimmed();
    m_agent = agent;
    const bool wasShowing = m_looking || !m_reason.isEmpty() || !m_hint.isEmpty() || !m_problem.isEmpty() || !m_also.isEmpty();
    clearAnswer();
    if (wasShowing) emit changed();
    if (m_text.size() < kMinimumCharacters || !m_enabled) return;
    m_pause.start();
}

void WorkspaceSuggestController::ask(const QJsonObject &params, int generation)
{
    m_looking = true;
    emit changed();
    m_rpc(QString::fromLatin1(method::WorkspaceSuggest), params, [this, generation](const RpcResult &r) {
        if (generation != m_generation || m_chosen) return;
        m_looking = false;
        if (!r.ok) {
            // An older Core has no such method: nothing to show. Any other failure is one quiet line.
            if (r.errorCode != error_code::MethodNotFound) m_problem = oneLine(r.errorMessage);
            emit changed();
            return;
        }
        const auto s = WorkspaceSuggestion::fromJson(r.result.toObject());
        m_problem = oneLine(s.problem);
        const bool sure = s.primary && (s.confidence == SuggestConfidence::High || s.confidence == SuggestConfidence::Medium);
        if (!sure) {
            QStringList names;
            if (s.primary) names << (s.primary->name.isEmpty() ? s.primary->path : s.primary->name);
            for (const auto &c : s.also) names << (c.name.isEmpty() ? c.path : c.name);
            m_hint = QStringLiteral("Not sure which repository this needs");
            if (!names.isEmpty() && m_problem.isEmpty())
                m_hint += QStringLiteral(". It could be ") + (names.size() == 1 ? names.first() : names.mid(0, names.size() - 1).join(QStringLiteral(", ")) + QStringLiteral(" or ") + names.last()) + QChar('.');
            if (!m_problem.isEmpty()) m_hint.clear(); // the problem says why; do not say it twice
            emit changed();
            return;
        }
        m_reason = oneLine(s.reason);
        m_also.clear();
        for (const auto &c : s.also)
            if (c.path != s.primary->path) m_also.append({c.path, c.name.isEmpty() ? folderName(c.path) : c.name, false});
        emit changed();
        emit repositorySuggested(s.primary->path);
    });
}

void WorkspaceSuggestController::setAlsoChecked(int index, bool checked)
{
    if (index < 0 || index >= m_also.size() || m_also[index].checked == checked) return;
    m_also[index].checked = checked;
    emit changed();
}

void WorkspaceSuggestController::addFolder(const QString &path)
{
    const QString p = path.trimmed();
    if (p.isEmpty()) return;
    for (const auto &a : m_added) if (a.path == p) return;
    m_added.append({p, folderName(p), true});
    emit changed();
}

void WorkspaceSuggestController::removeAdded(int index)
{
    if (index < 0 || index >= m_added.size()) return;
    m_added.removeAt(index);
    emit changed();
}

QStringList WorkspaceSuggestController::extraFolders(const QString &mainPath) const
{
    QStringList out;
    if (!m_enabled) return out;
    auto take = [&](const QString &path) { if (path != mainPath && !out.contains(path)) out << path; };
    for (const auto &o : m_also) if (o.checked) take(o.path);
    for (const auto &o : m_added) take(o.path);
    return out;
}

} // namespace sy
