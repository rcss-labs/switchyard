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
    for (const auto &o : m_folders.value(m_host).added) out << QVariantMap{{"path", o.path}, {"name", o.name}};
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
    m_folders.clear();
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
    if (local()) ask(QJsonObject{{"source_item_id", itemId}, {"agent", agent}}, m_generation);
}

void WorkspaceSuggestController::setHost(const QString &host)
{
    const QString name = host.isEmpty() ? QStringLiteral("local") : host;
    if (name == m_host) return;
    m_host = name;
    ++m_generation; // what is on its way no longer counts
    m_pause.stop();
    clearAnswer();
    emit changed();
    if (!local() || m_chosen) return;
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
    if (m_text.size() < kMinimumCharacters || !local()) return;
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
    auto &added = m_folders[m_host].added;
    for (const auto &a : added) if (a.path == p) return;
    added.append({p, folderName(p), true});
    emit changed();
}

void WorkspaceSuggestController::setTyped(const QString &text)
{
    if (typed() == text) return;
    m_folders[m_host].typed = text;
    emit changed();
}

void WorkspaceSuggestController::addTyped()
{
    const QString path = typed();
    m_folders[m_host].typed.clear();
    emit changed();
    addFolder(path);
}

void WorkspaceSuggestController::removeAdded(int index)
{
    auto &added = m_folders[m_host].added;
    if (index < 0 || index >= added.size()) return;
    added.removeAt(index);
    emit changed();
}

QStringList WorkspaceSuggestController::extraFolders(const QString &mainPath) const
{
    QStringList out;
    auto take = [&](const QString &path) { if (path != mainPath && !out.contains(path)) out << path; };
    if (!local()) return out; // until 0.1.3 Core refuses an agent on another computer that names a folder
    for (const auto &o : m_also) if (o.checked) take(o.path);
    const HostFolders here = m_folders.value(m_host);
    for (const auto &o : here.added) take(o.path);
    if (const QString typed = here.typed.trimmed(); !typed.isEmpty()) take(typed);
    return out;
}

} // namespace sy
