#include "viewstate.h"

#include <QDir>
#include <QStandardPaths>

ViewState::ViewState(const QString &filePath) : m_settings(filePath, QSettings::IniFormat) {}

QString ViewState::defaultPath()
{
    const QString dir = QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation);
    QDir().mkpath(dir);
    return dir + QStringLiteral("/view-state.ini");
}

QString ViewState::section() const { return m_settings.value("view/section", "inbox").toString(); }
void ViewState::setSection(const QString &s) { m_settings.setValue("view/section", s); }
QString ViewState::settingsSection() const { return m_settings.value("view/settingsSection", "general").toString(); }
void ViewState::setSettingsSection(const QString &s) { m_settings.setValue("view/settingsSection", s); }
QString ViewState::selectedAgent() const { return m_settings.value("view/selectedAgent").toString(); }
QVariantList ViewState::terminals() const
{
    QVariantList out;
    // A file that was edited or damaged must not make a list without end.
    const int count = qMin(m_settings.beginReadArray("terminals"), 200);
    for (int i = 0; i < count; ++i) {
        m_settings.setArrayIndex(i);
        out << QVariantMap{{"id", m_settings.value("id")}, {"name", m_settings.value("name")}, {"folder", m_settings.value("folder")}};
    }
    m_settings.endArray();
    return out;
}
void ViewState::setTerminals(const QVariantList &rows)
{
    m_settings.remove("terminals");
    m_settings.beginWriteArray("terminals", int(rows.size()));
    for (int i = 0; i < rows.size(); ++i) {
        m_settings.setArrayIndex(i);
        const QVariantMap row = rows[i].toMap();
        for (const char *key : {"id", "name", "folder"}) m_settings.setValue(key, row.value(key).toString());
    }
    m_settings.endArray();
}
QString ViewState::planAgent() const { return m_settings.value("plan/agent").toString(); }
void ViewState::setPlanAgent(const QString &id) { m_settings.setValue("plan/agent", id); }
void ViewState::setSelectedAgent(const QString &id) { m_settings.setValue("view/selectedAgent", id); }


QVariantMap ViewState::inboxFilter() const
{
    return {{"source", m_settings.value("inbox/source").toString()},
            {"unseenOnly", m_settings.value("inbox/unseenOnly", false).toBool()},
            {"showDismissed", m_settings.value("inbox/showDismissed", false).toBool()}};
}
void ViewState::setInboxFilter(const QString &source, bool unseenOnly, bool showDismissed)
{
    m_settings.setValue("inbox/source", source);
    m_settings.setValue("inbox/unseenOnly", unseenOnly);
    m_settings.setValue("inbox/showDismissed", showDismissed);
}
QString ViewState::groupAgentsBy() const { return m_settings.value("sidebar/groupBy", "state").toString(); }
void ViewState::setGroupAgentsBy(const QString &groupBy) { m_settings.setValue("sidebar/groupBy", groupBy); }
QStringList ViewState::recentAgents() const { return m_settings.value("jump/recent").toStringList(); }
void ViewState::setRecentAgents(const QStringList &ids) { m_settings.setValue("jump/recent", ids); }
QString ViewState::agentSearch() const { return m_settings.value("sidebar/search").toString(); }
void ViewState::setAgentSearch(const QString &text) { m_settings.setValue("sidebar/search", text); }

QVariantMap ViewState::skillFilters() const
{
    QVariantMap out;
    for (const char *key : {"cli", "kind", "scope", "text"}) out.insert(key, m_settings.value(QStringLiteral("skills/") + key).toString());
    return out;
}
void ViewState::setSkillFilters(const QVariantMap &filters)
{
    for (auto it = filters.cbegin(); it != filters.cend(); ++it) m_settings.setValue("skills/" + it.key(), it.value().toString());
}

QHash<quint64, QVariantMap> ViewState::boardAssignees() const
{
    QHash<quint64, QVariantMap> out;
    m_settings.beginGroup("boardAssignees");
    for (const QString &board : m_settings.childGroups()) {
        QVariantMap choice;
        for (const char *key : {"kind", "id", "name"}) choice.insert(key, m_settings.value(board + '/' + key).toString());
        out.insert(board.toULongLong(), choice);
    }
    m_settings.endGroup();
    return out;
}
void ViewState::setBoardAssignee(quint64 board, const QVariantMap &choice)
{
    const QString group = "boardAssignees/" + QString::number(board);
    m_settings.remove(group);
    for (auto it = choice.cbegin(); it != choice.cend(); ++it) m_settings.setValue(group + '/' + it.key(), it.value().toString());
}

QString ViewState::theme() const
{
    const QString t = m_settings.value("appearance/theme", "system").toString();
    return t == "light" || t == "dark" ? t : QStringLiteral("system");
}
void ViewState::setTheme(const QString &theme) { m_settings.setValue("appearance/theme", theme); }

bool ViewState::toolsOpen() const { return m_settings.value("sidebar/toolsOpen", false).toBool(); }
void ViewState::setToolsOpen(bool open) { m_settings.setValue("sidebar/toolsOpen", open); }

int ViewState::sidebarWidth() const { return m_settings.value("window/sidebarWidth", 0).toInt(); }
void ViewState::setSidebarWidth(int width) { m_settings.setValue("window/sidebarWidth", width); }
QByteArray ViewState::windowGeometry() const { return m_settings.value("window/geometry").toByteArray(); }
void ViewState::setWindowGeometry(const QByteArray &g) { m_settings.setValue("window/geometry", g); }
QString ViewState::relaunchedFor() const { return m_settings.value("update/relaunchedFor").toString(); }
void ViewState::setRelaunchedFor(const QString &version) { m_settings.setValue("update/relaunchedFor", version); m_settings.sync(); }
