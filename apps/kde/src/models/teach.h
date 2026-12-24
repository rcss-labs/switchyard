// "What agents should know" (docs/superpowers/specs/2026-12-23-progress-ready-teach-files-design.md, 34): the panel of
// one project and how many entries of each project are open. A line reaches the files only by the owner's click.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QVariantMap>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class TeachController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed) // for count()
    /// {project, name, loaded, state, looked, days, problem, notes, entries, refused}; an entry is
    /// {id, said, agents, line, state, words, files, pullUrl, busy, error}
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
public:
    TeachController(RpcFunction rpc, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    QVariantMap view() const;

    Q_INVOKABLE int count(const QString &project) const { return m_counts.value(project); }
    Q_INVOKABLE void open(const QString &project);
    Q_INVOKABLE void lookAgain();
    Q_INVOKABLE void setLine(const QString &project, const QString &id, const QString &line);
    Q_INVOKABLE void add(const QString &id);
    Q_INVOKABLE void refuse(const QString &id, bool undo = false);
    /// A line the owner changed and could still add.
    bool hasUnsaved() const;
    /// `teach_changed`.
    void projectChanged(const QString &project, int openEntries);

signals:
    void changed();

private:
    void request(const QString &method, const QString &project, QJsonObject params, const QString &entry = {});
    void take(const QString &project, const QJsonObject &view);
    void bump();

    RpcFunction m_rpc;
    bool m_supported = false;
    int m_revision = 0;
    QString m_project;
    QHash<QString, QJsonObject> m_views;
    QHash<QString, int> m_counts;
    QHash<QString, int> m_asked, m_taken;    ///< per project: an older answer never replaces a newer one
    QHash<QString, QString> m_lines, m_errors; ///< per project and entry
    QSet<QString> m_busy;
    QHash<QString, QString> m_listErrors;     ///< per project
};

} // namespace sy
