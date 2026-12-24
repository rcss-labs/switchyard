// The dropdown of the orange bar: opening it, the drafts, sending an answer to Core and typing what Core says to type,
// into the terminal of the agent that was asked and no other.
#pragma once

#include <QHash>
#include <QDateTime>
#include <QObject>
#include <QSet>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <memory>
#include <optional>

#include "models/insightcontrollers.h"
#include "models/question.h"

namespace sy {

/// The agent shows a dialog, which takes the next key that reaches its terminal.
inline bool hasDialog(const std::optional<Session> &s) { return s && s->question && s->question->kind != QLatin1String("message"); }

/// The terminals of the agents here, as far as answering needs them.
/// What happened in a terminal of this app: what stands in its prompt line cannot be read, only followed.
struct TerminalUse {
    QDateTime started;          ///< the program in it
    QDateTime inputAt;          ///< the last input of a line: the owner's, or text the app put there for them
    bool lastWasReturn = false; ///< that input was a Return: the line is empty
    quint64 inputs = 0;         ///< counts what the owner did, and each text the app pasted
};

class AnswerTerminals {
public:
    virtual ~AnswerTerminals() = default;
    /// 0 when the agent has no terminal here that takes input; another number once it was replaced.
    virtual quint64 typable(const QString &agent) const = 0;
    virtual void type(const QString &agent, const QString &bytes) = 0;
    /// The rows of the screen as the program has drawn it, wherever the view is scrolled to.
    virtual QStringList screen(const QString &agent) const = 0;
    /// Gives the terminal the keyboard and scrolls it to where `needle` begins; to the bottom when it is empty or not there.
    virtual void showAsked(const QString &agent, const QString &needle) = 0;
    virtual TerminalUse use(const QString &) const { return {}; }
};

class QuestionsController : public QObject {
    Q_OBJECT
    /// Core knows `sessions.answer`; false for an older one, whose bar is no button.
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool open READ open NOTIFY openChanged)
    /// {visible, title, place, finished} for the agent on screen.
    Q_PROPERTY(QVariantMap bar READ bar NOTIFY changed)
    /// {key, kind, text, detail, asker, questions}: changes only when what is asked does, so that the fields stay.
    Q_PROPERTY(QVariantMap card READ card NOTIFY cardChanged)
    /// {buttons: [{title, primary, enabled}], field, placeholder, fieldEnabled, send, sendPrimary, sendEnabled,
    /// choicesEnabled, sendsOnPick, note, noteKind}
    Q_PROPERTY(QVariantMap controls READ controls NOTIFY changed)
    /// What could not be delivered for an agent whose bar is gone.
    Q_PROPERTY(QString notice READ notice NOTIFY changed)
    /// Counts changes of the draft.
    Q_PROPERTY(int revision READ revision NOTIFY changed)
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    QuestionsController(RpcFunction rpc, SessionLookup session, QObject *parent = nullptr);

    void setTerminals(AnswerTerminals *terminals) { m_terminals = terminals; }
    void setPromptLimit(int ms) { m_promptLimit = ms; }
    /// How long Core has to answer before it is not known whether the answer arrived.
    void setAnswerLimit(int ms) { m_answerLimit = ms; }
    /// The session is gone: what was typed for it goes too.
    void forget(const QString &id);
    /// The list of agents was read anew: what belongs to any other is forgotten.
    void keepOnly(const QSet<QString> &ids);
    /// Enter follows pasted text after this: a CLI may take an Enter that comes at once for a part of the paste.
    void setEnterDelay(int ms) { m_enterDelay = ms; }

    /// How long the next question takes no answer after it took the answered one's place.
    void setSettleDelay(int ms) { m_settle.setInterval(ms); }
    /// Milliseconds, for the 15 s that a dialog is waited for.
    void setClock(std::function<qint64()> clock) { m_clock = std::move(clock); }

    void setAgent(const QString &id);
    /// A session is new or changed: an answer from anywhere, or the next question, closes the dropdown.
    void sessionChanged(const Session &session);
    /// An older Core answers "method not found"; a current one refuses a call without parameters.
    void probe();
    /// The terminal of an agent came or went.
    void terminalsChanged() { emit changed(); }

    bool supported() const { return m_supported; }
    bool open() const { return m_open; }
    /// Whether the owner closed the dropdown (or answered the last of it); false when it went by itself, and what
    /// they type must then not move on to the terminal.
    bool closedByOwner() const { return m_closedByOwner; }
    QVariantMap bar() const;
    QVariantMap card() const { return m_card; }
    QVariantMap controls() const;
    QString notice() const;
    int revision() const { return m_revision; }

    // The same for any agent, shown or not: the Questions page and the notifications use these.
    QVariantMap cardOf(const QString &id) const;
    QVariantMap controlsOf(const QString &id) const;
    /// Whether this app runs a terminal of the agent that takes input.
    bool canType(const QString &id) const { return m_terminals && m_terminals->typable(id) != 0; }
    /// Words stand in the prompt line: a message with a Return would send them too.
    bool lineStands(const QString &id) const;
    quint64 inputsOf(const QString &id) const { return m_terminals ? m_terminals->use(id).inputs : 0; }
    static QString lineStandsText() { return QStringLiteral("There is a line in its terminal. Nothing was sent."); }
    /// typeSteps for a message that ends with Return. `seen` is inputsOf() at the click: whatever the owner did since
    /// stops it, and `done` says so.
    void typeMessage(const QString &id, quint64 terminal, const QList<TerminalStep> &steps, quint64 seen,
                     std::function<void(const QString &)> done);
    Q_INVOKABLE QString draftTextFor(const QString &id) const;
    Q_INVOKABLE QString draftOwnFor(const QString &id, int question) const;
    Q_INVOKABLE bool pickedFor(const QString &id, int question, const QString &label) const;
    Q_INVOKABLE void setTextFor(const QString &id, const QString &text);
    Q_INVOKABLE void setOwnFor(const QString &id, int question, const QString &text);
    Q_INVOKABLE void pickFor(const QString &id, int question, int option, const QString &clicked = {});
    Q_INVOKABLE void clickFor(const QString &id, int index, const QString &clicked = {});
    Q_INVOKABLE void sendFor(const QString &id, const QString &clicked = {});

    std::optional<AgentAsk> ask(const QString &id) const;
    Q_INVOKABLE bool busy(const QString &id) const { return m_busy.contains(id); }
    /// A reply for a question that ended is kept as a draft for the agent's next message, never under another
    /// question. False when the agent is gone or has ended.
    bool keepReply(const QString &id, const QString &text);
    /// "ready", "sending", "sent", "failed" or "terminalOnly", and the sentence of the last two.
    QString phase(const QString &id, const QString &key) const;
    QString phaseSentence(const QString &id, const QString &key) const;
    AnswerDraft draft(const QString &id, const QString &key) const { return m_drafts.value({id, key}); }
    void setDraft(const AnswerDraft &draft, const QString &id, const QString &key);

    Q_INVOKABLE void toggle();
    Q_INVOKABLE void close();
    Q_INVOKABLE void dismissNotice();
    // The draft of the question on screen.
    Q_INVOKABLE QString draftText() const;
    Q_INVOKABLE QString draftOwn(int question) const;
    Q_INVOKABLE bool picked(int question, const QString &label) const;
    Q_INVOKABLE void setText(const QString &text);
    Q_INVOKABLE void setOwn(int question, const QString &text);
    /// A click on an option: picks it, or answers at once when that is all there is to answer.
    Q_INVOKABLE void pickOption(int question, int option, const QString &clicked = {});
    // `clicked` is the card's key at the click: nothing is sent for another question.
    Q_INVOKABLE void clickButton(int index, const QString &clicked = {});
    Q_INVOKABLE void send(const QString &clicked = {});
    Q_INVOKABLE void showInTerminal();
    /// Sends an answer to Core, then types what Core says, into this agent's terminal only.
    void answerAgent(const QJsonObject &answer, const QString &id);
    // A message that Core wrote for an agent ("Send to agent" of a pull request) takes the way of an answer: the
    // terminal is the one at the click, and nothing else is typed for that agent meanwhile.
    /// The terminal that would be typed into now; 0 when there is none or something is already on its way.
    quint64 reserve(const QString &id);
    /// Types Core's steps (none: nothing to type) and frees the agent; `done` gets a sentence when it was not typed.
    /// `held` is asked before each step, also after the wait before Return, with the number of texts typed so far;
    /// true: type no more.
    void typeSteps(const QString &id, quint64 terminal, const QList<TerminalStep> &steps, std::function<void(const QString &)> done,
                   std::function<bool(int pasted)> held = {});
    TerminalUse terminalUse(const QString &id) const { return m_terminals ? m_terminals->use(id) : TerminalUse{}; }
    /// A dialog, or anything else the program asks in its terminal: a Return there sends no line.
    bool dialogOpen(const QString &id) const;
    quint64 terminalOf(const QString &id) const { return m_terminals ? m_terminals->typable(id) : 0; }
    /// Enter, `y` or a digit was pressed in this agent's terminal: Core cannot see that a permission or a plan was
    /// answered there.
    Q_INVOKABLE void ownerAnsweredInTerminal(const QString &id);

signals:
    void changed();
    void cardChanged();
    void openChanged();
    /// The dropdown went without the owner's doing: the keyboard needs a place where typing does nothing.
    void closedByItself();
    /// Something was not delivered, or was too late. `onScreen` says whether its agent is the one looked at.
    void failed(const QString &id, const QString &sentence, bool onScreen);
    /// Core has no hook to hand the answer to: only the terminal can answer this one now.
    void terminalOnly(const QString &id, const QString &sentence);
    /// An answer ended with nothing to say about it: delivered, or given up without sending.
    void endedQuietly(const QString &id);

private:
    using Place = QPair<QString, QString>;
    struct Phase { QString name, sentence; };
    struct Typing {
        std::function<bool(int pasted)> held = {};
        int pastes = 0; ///< texts typed so far
        QString id, key, questionId;
        QList<TerminalStep> steps;
        QJsonObject answer;
        quint64 terminal = 0;
        int next = 0;
        bool pasted = false, waited = false;
        QString dialog, command; // to be seen on the screen before anything is sent
        qint64 deadline = 0, dialogDeadline = 0;
        std::function<void(const QString &)> done; // set for a message that answers no question
    };
    void setOpen(bool open, bool byOwner = true);
    void refresh();
    bool isStale(const QString &id, const QString &clicked) const;
    void dropDrafts(const QString &id);
    AnswerControls controlsFor(const AgentAsk &ask, const Session &session) const;
    void began(const QString &id, const QString &key);
    void ended(const QString &id, const QString &key, const Phase &phase);
    void report(const QString &sentence, const QString &id, const QString &sentKey, const QJsonObject &unsent);
    void awaitDialog(std::shared_ptr<Typing> typing);
    void stopWaiting(const QString &id);
    void deliver(std::shared_ptr<Typing> typing);
    void typeNext(std::shared_ptr<Typing> typing);
    void typed(std::shared_ptr<Typing> typing, const QString &problem);
    bool atPrompt(const QString &id) const;
    void editDraft(const QString &id, const std::function<void(AnswerDraft &, const AgentAsk &)> &edit);

    RpcFunction m_rpc;
    SessionLookup m_session;
    AnswerTerminals *m_terminals = nullptr;
    int m_promptLimit = 5000, m_enterDelay = 120, m_answerLimit = 30000, m_revision = 0;
    bool m_supported = false, m_open = false, m_closedByOwner = true;
    std::function<qint64()> m_clock;
    QTimer m_settle; // runs while the next question takes no answer yet
    QString m_agent;
    QVariantMap m_card;
    QHash<Place, AnswerDraft> m_drafts;
    QHash<Place, Phase> m_phases;
    QSet<QString> m_busy, m_reported, m_withdrawn; // withdrawn: the question went while its answer was on the way
    QHash<QString, QString> m_failures, m_keys;
    QHash<QString, std::shared_ptr<Typing>> m_waits; // answers that wait for their dialog, by agent
};

} // namespace sy
