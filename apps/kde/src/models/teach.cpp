#include "models/teach.h"

#include <QDateTime>
#include <QJsonArray>
#include <QLocale>

#include "client/wire.h"

namespace sy {

namespace {
QString key(const QString &project, const QString &id) { return project + QChar(u'\n') + id; }

QString words(const QJsonObject &entry)
{
    const QString state = entry.value("state").toString();
    if (state == "pull_request") {
        const QString number = entry.value("pull_url").toString().section('/', -1);
        return number.isEmpty() ? QStringLiteral("In a pull request") : QStringLiteral("In pull request #%1").arg(number);
    }
    if (state == "branch") return QStringLiteral("On branch %1: merge it").arg(entry.value("branch").toString(QStringLiteral("switchyard/agents-know")));
    if (state == "merged") return QStringLiteral("Agents know it");
    if (state == "already_there") return QStringLiteral("Already there");
    if (state == "adding") return QStringLiteral("Adding\u2026");
    return {};
}
}

TeachController::TeachController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)) {}

void TeachController::bump()
{
    ++m_revision;
    emit changed();
}

void TeachController::setSupported(bool on)
{
    m_supported = on;
    if (on && !m_project.isEmpty()) request(QStringLiteral("teach.list"), m_project, {});
    bump();
}

void TeachController::open(const QString &project)
{
    if (!m_supported || project.isEmpty()) return;
    m_project = project;
    m_listErrors.remove(project);
    bump();
    request(QStringLiteral("teach.list"), project, {});
}

void TeachController::lookAgain()
{
    if (!m_supported || m_project.isEmpty()) return;
    request(QStringLiteral("teach.look"), m_project, {});
}

void TeachController::setLine(const QString &project, const QString &id, const QString &line)
{
    if (id.isEmpty()) return;
    m_lines.insert(key(project, id), line);
    if (m_errors.remove(key(project, id))) bump();
}

void TeachController::add(const QString &id)
{
    const QString k = key(m_project, id);
    if (!m_supported || m_busy.contains(k)) return;
    QJsonObject params{{"id", id}};
    // Only a line the owner changed is sent: otherwise the proposed one is Core's own.
    const auto typed = m_lines.constFind(k);
    for (const auto &value : m_views.value(m_project).value("entries").toArray()) {
        const QJsonObject entry = value.toObject();
        if (entry.value("id").toString() == id && typed != m_lines.constEnd() && *typed != entry.value("line").toString())
            params.insert("line", *typed);
    }
    request(QStringLiteral("teach.add"), m_project, params, id);
}

bool TeachController::hasUnsaved() const
{
    for (auto view = m_views.constBegin(); view != m_views.constEnd(); ++view)
        for (const auto &value : view->value("entries").toArray()) {
            const QJsonObject entry = value.toObject();
            const auto typed = m_lines.constFind(key(view.key(), entry.value("id").toString()));
            if (entry.value("state").toString() == "open" && typed != m_lines.constEnd() && *typed != entry.value("line").toString()) return true;
        }
    return false;
}

void TeachController::refuse(const QString &id, bool undo)
{
    if (!m_supported || m_busy.contains(key(m_project, id))) return;
    QJsonObject params{{"id", id}};
    if (undo) params.insert("undo", true);
    request(QStringLiteral("teach.refuse"), m_project, params, id);
}

void TeachController::request(const QString &method, const QString &project, QJsonObject params, const QString &entry)
{
    params.insert("project", project);
    const QString k = entry.isEmpty() ? QString() : key(project, entry);
    if (!k.isEmpty()) {
        m_busy.insert(k);
        m_errors.remove(k);
        bump();
    }
    const int asked = ++m_asked[project];
    m_rpc(method, params, [this, project, k, asked](const RpcResult &r) {
        m_busy.remove(k);
        if (!r.ok) {
            if (k.isEmpty()) m_listErrors.insert(project, r.errorMessage);
            else m_errors.insert(k, r.errorMessage);
            bump();
            return;
        }
        m_listErrors.remove(project);
        if (asked > m_taken.value(project)) {
            m_taken.insert(project, asked);
            take(project, r.result.toObject());
        }
        bump();
    });
}

void TeachController::take(const QString &project, const QJsonObject &view)
{
    m_views.insert(project, view);
    int open = 0;
    for (const auto &value : view.value("entries").toArray()) open += value.toObject().value("state").toString() == "open";
    m_counts.insert(project, open);
}

void TeachController::projectChanged(const QString &project, int openEntries)
{
    m_counts.insert(project, openEntries);
    bump();
    if (project == m_project && m_supported) request(QStringLiteral("teach.list"), project, {});
}

QVariantMap TeachController::view() const
{
    if (m_project.isEmpty()) return {};
    const QJsonObject view = m_views.value(m_project);
    QVariantList shown, refused;
    for (const auto &value : view.value("entries").toArray()) {
        const QJsonObject entry = value.toObject();
        const QString id = entry.value("id").toString(), state = entry.value("state").toString(), k = key(m_project, id);
        const int agents = entry.value("conversations").toInt();
        const bool open = state == "open";
        QVariantMap out{{"id", id}, {"said", entry.value("said").toString()},
                        {"agents", agents == 1 ? QStringLiteral("1 agent") : QStringLiteral("%1 agents").arg(agents)},
                        {"line", open ? m_lines.value(k, entry.value("line").toString()) : entry.value("line").toString()},
                        {"state", state}, {"words", words(entry)}, {"pullUrl", entry.value("pull_url").toString()},
                        {"busy", m_busy.contains(k)}, {"error", m_errors.value(k)}};
        (state == "refused" ? refused : shown) << out;
    }
    const QDateTime looked = QDateTime::fromString(view.value("looked_at").toString(), Qt::ISODateWithMs);
    const QString problem = view.value("problem").toString();
    return {{"project", m_project}, {"name", m_project.section('/', -1)}, {"loaded", m_views.contains(m_project)},
            {"state", view.value("state").toString()},
            {"looked", looked.isValid() ? QLocale(QLocale::English).toString(looked.toLocalTime(), QStringLiteral("d MMM, HH:mm")) : QString()},
            {"days", view.value("days").toInt(30)}, {"problem", m_listErrors.value(m_project, problem)},
            {"notes", view.value("notes").toVariant().toStringList()}, {"entries", shown}, {"refused", refused}};
}

} // namespace sy
