// The state behind the repository field of "New agent" and "Send to agent": asks `workspace.suggest`, decides which
// answers still count.
// A Core without the method (-32601) gives no suggestion and no message.
#pragma once

#include <QObject>
#include <QTimer>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class WorkspaceSuggestController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool looking READ looking NOTIFY changed)        // "Finding the right repository..."
    Q_PROPERTY(QString reason READ reason NOTIFY changed)       // one plain line, empty when there is none
    Q_PROPERTY(QString hint READ hint NOTIFY changed)           // "Not sure which repository this needs ..." when nothing was filled in
    Q_PROPERTY(QString problem READ problem NOTIFY changed)     // one quiet line
public:
    explicit WorkspaceSuggestController(RpcFunction rpc, QObject *parent = nullptr);
    bool looking() const { return m_looking; }
    QString reason() const { return m_reason; }
    QString hint() const { return m_hint; }
    QString problem() const { return m_problem; }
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
    /// or filled in; coming back asks again for what is on screen.
    Q_INVOKABLE void setHost(const QString &host);

signals:
    void changed();
    /// A high or medium confidence answer for the question still on screen: put this path in the field.
    void repositorySuggested(const QString &path);

private:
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
};

} // namespace sy
