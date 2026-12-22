// The state behind the repository field of "New agent" and "Send to agent": asks `workspace.suggest`, decides which
// answers still count, and keeps the other repositories and folders the owner may open for the agent.
// A Core without the method (-32601) gives no suggestion and no message.
#pragma once

#include <QHash>
#include <QObject>
#include <QTimer>
#include <QVariantList>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class WorkspaceSuggestController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool looking READ looking NOTIFY changed)        // "Finding the right repository..."
    Q_PROPERTY(QString reason READ reason NOTIFY changed)       // one plain line, empty when there is none
    Q_PROPERTY(QString hint READ hint NOTIFY changed)           // "Not sure which repository this needs ..." when nothing was filled in
    Q_PROPERTY(QString problem READ problem NOTIFY changed)     // one quiet line
    Q_PROPERTY(QVariantList also READ also NOTIFY changed)      // [{path, name, checked}] other repositories the work may touch
    Q_PROPERTY(QVariantList added READ added NOTIFY changed)    // [{path, name}] folders the owner added for the chosen host
    Q_PROPERTY(QString typed READ typed NOTIFY changed)         // what stands in the field for a folder on another host
public:
    explicit WorkspaceSuggestController(RpcFunction rpc, QObject *parent = nullptr);
    bool looking() const { return m_looking; }
    QString reason() const { return m_reason; }
    QString hint() const { return m_hint; }
    QString problem() const { return m_problem; }
    QVariantList also() const;
    QVariantList added() const;
    QString typed() const { return m_folders.value(m_host).typed; }
    /// How long typing must pause before the text is sent, and how much text it takes. Tests shorten the pause.
    void setPauseMs(int ms) { m_pause.setInterval(ms); }
    static constexpr int kMinimumCharacters = 20;

    /// An inbox item is being sent to an agent: ask at once.
    Q_INVOKABLE void startForItem(const QString &itemId, const QString &agent);
    /// The text of a new agent changed: ask after the pause, if there is enough of it.
    Q_INVOKABLE void textEdited(const QString &text, const QString &agent);
    /// The owner picked, typed or switched something the suggestion would fill: nothing is filled in afterwards.
    Q_INVOKABLE void ownerChose();
    /// The window opened or closed (or Create was pressed): forget everything; an answer on its way is dropped.
    Q_INVOKABLE void reset();
    /// The computer the agent will run on. The candidates are folders on this one, so for another host nothing is asked
    /// or filled in, and only the folders typed for it are sent; coming back asks again for what is on screen.
    Q_INVOKABLE void setHost(const QString &host);
    Q_INVOKABLE void setAlsoChecked(int index, bool checked);
    Q_INVOKABLE void addFolder(const QString &path);
    /// A folder on another host is typed: the folder dialog shows only this computer. What was typed counts even when
    /// the owner did not press Add.
    Q_INVOKABLE void setTyped(const QString &text);
    Q_INVOKABLE void addTyped();
    Q_INVOKABLE void removeAdded(int index);
    /// The `extra_folders` of the request: ticked repositories (this computer only) and folders added or typed for the
    /// chosen host, never `mainPath`, each once.
    Q_INVOKABLE QStringList extraFolders(const QString &mainPath) const;

signals:
    void changed();
    /// A high or medium confidence answer for the question still on screen: put this path in the field.
    void repositorySuggested(const QString &path);

private:
    struct Offered { QString path, name; bool checked = false; };
    struct HostFolders { QList<Offered> added; QString typed; };
    bool local() const { return m_host == QLatin1String("local"); }
    void ask(const QJsonObject &params, int generation);
    void clearAnswer();
    RpcFunction m_rpc;
    QTimer m_pause;
    int m_generation = 0;
    bool m_chosen = false, m_looking = false;
    QString m_host = QStringLiteral("local");
    QString m_text, m_agent, m_itemId;
    QString m_reason, m_hint, m_problem;
    QList<Offered> m_also;
    QHash<QString, HostFolders> m_folders; // by host: a folder picked on this computer means nothing on another one
};

} // namespace sy
