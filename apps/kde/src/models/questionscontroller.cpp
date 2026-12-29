#include "models/questionscontroller.h"

#include <QDateTime>
#include <QPointer>
#include <QTimer>
#include <memory>

namespace sy {

namespace {
const QString ready = QStringLiteral("ready");
const QString kAnswer = QStringLiteral("sessions.answer");
const QString kUnknown = QStringLiteral("It is not known whether the answer arrived.");
constexpr qint64 kDialogLimit = 15000;
QString kindName(AgentAsk::Kind kind)
{
    static const QStringList names{"permission", "choice", "plan", "message", "finished", "terminal", "unknown"};
    return names.at(int(kind));
}
bool hasEnded(const Session &s) { return s.state == SessionState::Done || s.state == SessionState::Failed; }
}

QuestionsController::QuestionsController(RpcFunction rpc, SessionLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session))
{
    m_clock = [] { return QDateTime::currentMSecsSinceEpoch(); };
    m_settle.setSingleShot(true);
    m_settle.setInterval(500);
    connect(&m_settle, &QTimer::timeout, this, &QuestionsController::refresh);
}

std::optional<AgentAsk> QuestionsController::ask(const QString &id) const
{
    const auto s = m_session(id);
    return s ? askOf(*s) : std::nullopt;
}

QVariantMap QuestionsController::cardOf(const QString &id) const
{
    const auto a = ask(id);
    if (!a) return {};
    QVariantList questions;
    for (const auto &c : a->questions) {
        QVariantList options;
        for (const auto &o : c.options) options << QVariantMap{{"label", o.label}, {"description", o.description}};
        questions << QVariantMap{{"question", c.question}, {"header", c.header}, {"multi", c.multi}, {"options", options}};
    }
    return {{"key", id + "/" + a->key}, {"kind", kindName(a->kind)}, {"title", a->title}, {"text", a->text}, {"detail", a->detail},
            {"asker", a->asker}, {"questions", questions}};
}

void QuestionsController::refresh()
{
    ++m_revision;
    const QVariantMap card = cardOf(m_agent);
    if (card != m_card) {
        m_card = card;
        emit cardChanged();
    }
    emit changed();
}

void QuestionsController::setOpen(bool open, bool byOwner)
{
    if (open == m_open) return;
    m_open = open;
    m_closedByOwner = byOwner;
    m_settle.stop();
    emit openChanged();
    if (!open && !byOwner) emit closedByItself();
}

void QuestionsController::setAgent(const QString &id)
{
    if (id == m_agent) return;
    close();
    stopWaiting(m_agent); // the owner left: nothing is sent
    m_agent = id;
    refresh();
}

void QuestionsController::sessionChanged(const Session &session)
{
    const auto a = askOf(session);
    const QString key = a ? a->key : QString();
    const bool changedQuestion = m_keys.contains(session.id) && m_keys.value(session.id) != key;
    const QString before = m_keys.value(session.id);
    m_keys.insert(session.id, key);
    if (changedQuestion) {
        stopWaiting(session.id);
        // Should Core ask it again under the same id, nothing that was said about it before counts.
        m_reported.remove(before);
        if (m_busy.contains(session.id)) m_withdrawn.insert(session.id);
        // Answered from the dropdown, and the next question is there with it: it takes the old one's place.
        const QString was = m_phases.value({session.id, before}).name; // empty for one that still waited
        const bool answeredHere = was == QLatin1String("sending") || was == QLatin1String("sent");
        const bool follows = answeredHere && a && !a->questionId.isEmpty();
        // What was sent or refused belongs to the old question.
        m_phases.removeIf([&](auto it) { return it.key().first == session.id && it.value().name != QLatin1String("sending"); });
        // Not `close`: a failure that the owner has not seen stays. One in the open dropdown was seen.
        if (session.id == m_agent && m_open) {
            m_failures.remove(session.id);
            if (follows) m_settle.start(); // a double click must not answer it
            else setOpen(false, answeredHere);
        }
    }
    if (hasEnded(session)) dropDrafts(session.id);
    if (session.id == m_agent) refresh();
}

void QuestionsController::probe()
{
    m_rpc(kAnswer, {}, [this](const RpcResult &r) {
        if (!r.ok && r.errorCode == error_code::Disconnected) return;
        m_supported = r.ok || r.errorCode != error_code::MethodNotFound;
        refresh();
    });
}

QVariantMap QuestionsController::bar() const
{
    const auto a = ask(m_agent);
    if (!a) return {{"visible", false}};
    QString title = a->title;
    if (const QString failure = m_failures.value(m_agent); !m_open && !failure.isEmpty())
        title = failure.endsWith(kUnknown) ? kUnknown.left(kUnknown.size() - 1) : QStringLiteral("The answer was not sent");
    return {{"visible", true}, {"title", title}, {"place", a->place}, {"finished", a->kind == AgentAsk::Kind::Finished}};
}

QString QuestionsController::phase(const QString &id, const QString &key) const
{
    if (const auto it = m_phases.constFind({id, key}); it != m_phases.cend()) return it->name;
    return m_failures.contains(id) ? QStringLiteral("failed") : ready;
}

QString QuestionsController::phaseSentence(const QString &id, const QString &key) const
{
    if (const auto it = m_phases.constFind({id, key}); it != m_phases.cend()) return it->sentence;
    return m_failures.value(id);
}

AnswerControls QuestionsController::controlsFor(const AgentAsk &a, const Session &session) const
{
    const QString now = phase(session.id, a.key);
    return AnswerControls::of(a, session.agent, m_terminals && m_terminals->typable(session.id) != 0, now == QLatin1String("terminalOnly"),
                              m_busy.contains(session.id) || now == QLatin1String("sent") || (m_settle.isActive() && session.id == m_agent), draft(session.id, a.key));
}

QVariantMap QuestionsController::controls() const { return controlsOf(m_agent); }

QVariantMap QuestionsController::controlsOf(const QString &id) const
{
    const auto s = m_session(id);
    const auto a = s ? askOf(*s) : std::nullopt;
    if (!a) return {};
    const AnswerControls c = controlsFor(*a, *s);
    QVariantList buttons;
    for (const auto &b : c.buttons) buttons << QVariantMap{{"title", b.title}, {"primary", b.primary}, {"enabled", b.enabled}};
    const QString now = phase(id, a->key);
    QString note, noteKind = now;
    if (now == QLatin1String("failed") || now == QLatin1String("terminalOnly")) note = phaseSentence(id, a->key);
    else if (now == QLatin1String("sending") || now == QLatin1String("waiting")) note = QStringLiteral("Sending\u2026");
    else if (now == QLatin1String("sent")) note = QStringLiteral("Sent. Waiting for the agent\u2026");
    else if (!c.reason.isEmpty()) { note = c.reason; noteKind = QStringLiteral("reason"); }
    return {{"buttons", buttons}, {"field", c.hasField}, {"placeholder", c.placeholder}, {"fieldEnabled", c.fieldEnabled},
            {"send", c.send.has_value()}, {"sendPrimary", c.send && c.send->primary}, {"sendEnabled", c.send && c.send->enabled},
            {"choicesEnabled", c.choicesEnabled}, {"sendsOnPick", c.sendsOnPick}, {"note", note}, {"noteKind", noteKind}};
}

QString QuestionsController::notice() const { return ask(m_agent) ? QString() : m_failures.value(m_agent); }

void QuestionsController::dismissNotice()
{
    m_failures.remove(m_agent);
    refresh();
}

void QuestionsController::setDraft(const AnswerDraft &draft, const QString &id, const QString &key)
{
    if (draft.isEmpty()) m_drafts.remove({id, key});
    else m_drafts.insert({id, key}, draft);
    if (id == m_agent) refresh();
    else { ++m_revision; emit changed(); }
}

void QuestionsController::forget(const QString &id)
{
    stopWaiting(id);
    dropDrafts(id);
    m_reported.remove(m_keys.value(id));
    m_phases.removeIf([&](auto it) { return it.key().first == id; });
    m_failures.remove(id);
    m_keys.remove(id);
    m_busy.remove(id);
}

void QuestionsController::keepOnly(const QSet<QString> &ids)
{
    QSet<QString> known(m_keys.keyBegin(), m_keys.keyEnd());
    for (auto it = m_drafts.keyBegin(); it != m_drafts.keyEnd(); ++it) known.insert(it->first);
    known.unite(QSet<QString>(m_failures.keyBegin(), m_failures.keyEnd()));
    for (const QString &id : std::as_const(known))
        if (!ids.contains(id)) forget(id);
}

void QuestionsController::dropDrafts(const QString &id)
{
    m_drafts.removeIf([&](auto it) { return it.key().first == id; });
}

void QuestionsController::toggle()
{
    if (m_open) return close();
    if (!m_supported || !ask(m_agent)) return;
    setOpen(true);
    refresh();
}

void QuestionsController::close()
{
    if (!m_open) return;
    setOpen(false);
    m_failures.remove(m_agent); // seen
    refresh();
}

QString QuestionsController::draftTextFor(const QString &id) const
{
    const auto a = ask(id);
    return a ? draft(id, a->key).text : QString();
}

QString QuestionsController::draftOwnFor(const QString &id, int question) const
{
    const auto a = ask(id);
    return a ? draft(id, a->key).own.value(question) : QString();
}

bool QuestionsController::pickedFor(const QString &id, int question, const QString &label) const
{
    const auto a = ask(id);
    return a && draft(id, a->key).picked.value(question).contains(label);
}

QString QuestionsController::draftText() const { return draftTextFor(m_agent); }
QString QuestionsController::draftOwn(int question) const { return draftOwnFor(m_agent, question); }
bool QuestionsController::picked(int question, const QString &label) const { return pickedFor(m_agent, question, label); }

void QuestionsController::editDraft(const QString &id, const std::function<void(AnswerDraft &, const AgentAsk &)> &edit)
{
    const auto a = ask(id);
    if (!a) return;
    AnswerDraft d = draft(id, a->key);
    edit(d, *a);
    setDraft(d, id, a->key);
}

void QuestionsController::setTextFor(const QString &id, const QString &text)
{
    editDraft(id, [&](AnswerDraft &d, const AgentAsk &) { d.text = text; });
}

void QuestionsController::setOwnFor(const QString &id, int question, const QString &text)
{
    editDraft(id, [&](AnswerDraft &d, const AgentAsk &a) {
        if (question >= 0 && question < a.questions.size()) d.setOwn(text, question, a.questions[question].multi);
    });
}

void QuestionsController::setText(const QString &text) { setTextFor(m_agent, text); }
void QuestionsController::setOwn(int question, const QString &text) { setOwnFor(m_agent, question, text); }

bool QuestionsController::isStale(const QString &id, const QString &clicked) const
{
    return !clicked.isEmpty() && clicked != cardOf(id).value("key").toString();
}

void QuestionsController::pickFor(const QString &id, int question, int option, const QString &clicked)
{
    if (isStale(id, clicked)) return;
    const auto s = m_session(id);
    const auto a = s ? askOf(*s) : std::nullopt;
    if (!a || question < 0 || question >= a->questions.size() || option < 0 || option >= a->questions[question].options.size()) return;
    const AnswerControls c = controlsFor(*a, *s);
    if (!c.choicesEnabled) return;
    const ChoiceQuestion &q = a->questions[question];
    const QString label = q.options[option].label;
    if (c.sendsOnPick) answerAgent(answer::choices({{q.question, label}}), id);
    else editDraft(id, [&](AnswerDraft &d, const AgentAsk &) { d.pick(label, question, q.multi); });
}

void QuestionsController::clickFor(const QString &id, int index, const QString &clicked)
{
    if (isStale(id, clicked)) return;
    const auto s = m_session(id);
    const auto a = s ? askOf(*s) : std::nullopt;
    if (!a) return;
    const AnswerControls c = controlsFor(*a, *s);
    if (index >= 0 && index < c.buttons.size() && c.buttons[index].enabled) answerAgent(c.buttons[index].answer, id);
}

void QuestionsController::sendFor(const QString &id, const QString &clicked)
{
    if (isStale(id, clicked)) return;
    const auto s = m_session(id);
    const auto a = s ? askOf(*s) : std::nullopt;
    if (!a) return;
    const AnswerControls c = controlsFor(*a, *s);
    if (c.send && c.send->enabled) answerAgent(c.send->answer, id);
}

void QuestionsController::pickOption(int question, int option, const QString &clicked) { pickFor(m_agent, question, option, clicked); }
void QuestionsController::clickButton(int index, const QString &clicked) { clickFor(m_agent, index, clicked); }
void QuestionsController::send(const QString &clicked) { sendFor(m_agent, clicked); }

void QuestionsController::showInTerminal()
{
    const auto a = ask(m_agent);
    close();
    // With the terminal elsewhere, the area says so itself.
    if (!a || !m_terminals || m_terminals->typable(m_agent) == 0) return;
    m_terminals->showAsked(m_agent, a->kind == AgentAsk::Kind::Message ? a->title : QString());
}

void QuestionsController::began(const QString &id, const QString &key)
{
    m_busy.insert(id);
    m_withdrawn.remove(id);
    m_failures.remove(id);
    m_phases.insert({id, key}, {QStringLiteral("sending"), {}});
    refresh();
}

void QuestionsController::ended(const QString &id, const QString &key, const Phase &phase)
{
    m_busy.remove(id);
    if (phase.name == ready) m_phases.remove({id, key});
    else m_phases.insert({id, key}, phase);
    refresh();
}

void QuestionsController::answerAgent(const QJsonObject &answer, const QString &id)
{
    const auto a = ask(id);
    if (!a || m_busy.contains(id)) return;
    auto typing = std::make_shared<Typing>();
    typing->id = id;
    typing->key = a->key;
    typing->questionId = a->questionId;
    typing->answer = answer;
    // Before the call: the steps go to the terminal that was there at the click, or nowhere.
    typing->terminal = m_terminals ? m_terminals->typable(id) : 0;
    began(id, a->key);
    const auto s = m_session(id);
    if (s && s->question && !s->question->dialog.isEmpty()) {
        // Codex takes no key before its dialog is there, and the answer must not be taken for given.
        typing->dialog = s->question->dialog;
        typing->command = s->question->dialogCommand;
        typing->dialogDeadline = m_clock() + kDialogLimit;
        m_phases.insert({id, a->key}, {QStringLiteral("waiting"), {}});
        m_waits.insert(id, typing);
        refresh();
        awaitDialog(typing);
    } else {
        deliver(typing);
    }
}

void QuestionsController::awaitDialog(std::shared_ptr<Typing> typing)
{
    const QString &id = typing->id, &key = typing->key;
    if (m_waits.value(id) != typing) return; // given up
    if (m_terminals && showsDialog(m_terminals->screen(id), typing->dialog, typing->command)) {
        m_waits.remove(id);
        m_phases.insert({id, key}, {QStringLiteral("sending"), {}});
        refresh();
        return deliver(typing);
    }
    if (m_clock() >= typing->dialogDeadline) {
        m_waits.remove(id);
        ended(id, key, {ready, {}});
        return report(QStringLiteral("The question has not appeared in the terminal yet. Nothing was sent."), id, key, typing->answer);
    }
    QTimer::singleShot(50, this, [this, typing] { awaitDialog(typing); });
}

void QuestionsController::stopWaiting(const QString &id)
{
    const auto typing = m_waits.take(id);
    if (!typing) return;
    ended(id, typing->key, {ready, {}});
    emit endedQuietly(id);
}

void QuestionsController::deliver(std::shared_ptr<Typing> typing)
{
    const QString id = typing->id;
    // Another question may have taken its place since the click, also during the wait for the dialog.
    if (const auto a = ask(id); !a || a->key != typing->key) {
        ended(id, typing->key, {ready, {}});
        return report(QStringLiteral("The answer was not sent: the agent asks something else now."), id, typing->key, typing->answer);
    }
    const QJsonValue question = typing->questionId.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(typing->questionId);
    const QJsonObject params{{"id", id}, {"question_id", question}, {"answer", typing->answer}};
    auto unknown = [this, typing](const QString &why) {
        ended(typing->id, typing->key, {ready, {}});
        report(why + ' ' + kUnknown, typing->id, typing->key, typing->answer);
    };
    // One of the two counts: the reply, or the time that ran out.
    auto *limit = new QTimer(this);
    limit->setSingleShot(true);
    auto waiting = std::make_shared<bool>(true);
    connect(limit, &QTimer::timeout, this, [limit, waiting, unknown] {
        limit->deleteLater();
        *waiting = false;
        unknown(QStringLiteral("Switchyard Core did not answer in time."));
    });
    limit->start(m_answerLimit);
    m_rpc(kAnswer, params, [this, typing, limit = QPointer<QTimer>(limit), waiting, unknown](const RpcResult &r) {
        if (!*waiting) return;
        *waiting = false;
        if (limit) { limit->stop(); limit->deleteLater(); }
        const QString &id = typing->id, &key = typing->key;
        if (!r.ok && r.sent) {
            unknown(QStringLiteral("The connection to Switchyard Core was lost."));
        } else if (!r.ok && r.errorCode == error_code::QuestionGone) {
            ended(id, key, {ready, {}});
            if (m_agent == id) setOpen(false, false);
            const QString sentence = QStringLiteral("That question was already answered. Nothing was sent.");
            m_failures.insert(id, sentence);
            refresh();
            emit failed(id, sentence, m_agent == id);
        } else if (!r.ok && r.errorCode == error_code::NoHook) {
            const QString sentence = QStringLiteral("Switchyard can no longer answer this one. Answer it in the terminal.");
            ended(id, key, {QStringLiteral("terminalOnly"), sentence});
            emit terminalOnly(id, sentence);
        } else if (!r.ok) {
            ended(id, key, {ready, {}});
            report("The answer was not sent: " + r.errorMessage, id, key, typing->answer);
        } else if (const auto steps = stepsFromJson(r.result.toObject().value("type").toArray())) {
            typing->steps = *steps;
            typeNext(typing);
        } else {
            typed(typing, QStringLiteral("The answer was not sent: this version of the app does not know what to type. Update Switchyard."));
        }
    });
}

/// Says so where the owner looks, and keeps what was typed.
void QuestionsController::report(const QString &sentence, const QString &id, const QString &sentKey, const QJsonObject &unsent)
{
    const auto a = ask(id);
    const auto s = m_session(id);
    if (const QString text = unsent.value("text").toString(); !text.isEmpty() && s && !hasEnded(*s)) {
        // Never under another question: then it waits for the finished turn.
        const QString key = a && a->key == sentKey ? sentKey : QStringLiteral("finished");
        AnswerDraft d = draft(id, key);
        if (d.text.isEmpty()) d.text = text;
        setDraft(d, id, key);
    }
    m_failures.insert(id, sentence);
    // A dropdown the owner closed stays closed; the bar says it.
    const bool onScreen = m_agent == id;
    refresh();
    emit failed(id, sentence, onScreen);
}

bool QuestionsController::dialogOpen(const QString &id) const
{
    const auto s = m_session(id);
    return s && (hasDialog(s) || (s->state == SessionState::WaitingOnMe && s->waitingReason == WaitingReason::Terminal));
}

bool QuestionsController::atPrompt(const QString &id) const
{
    const auto s = m_session(id);
    return s && s->state == SessionState::WaitingOnMe && s->waitingReason == WaitingReason::Question && !hasDialog(s);
}

void QuestionsController::typeNext(std::shared_ptr<Typing> typing)
{
    const bool text = std::any_of(typing->steps.cbegin(), typing->steps.cend(), [](const auto &s) { return s.type == TerminalStep::Type::Paste; });
    const QString what = text ? QStringLiteral("The text") : QStringLiteral("The answer");
    const QString elsewhere = what + " was not sent. This agent's terminal is not the one it was.";
    const QString asksElse = what + " was not sent: the agent asks something else now.";
    while (typing->next < typing->steps.size()) {
        // The session and its terminal are still those of the click.
        if (!m_terminals || typing->terminal == 0 || !m_session(typing->id) || m_terminals->typable(typing->id) != typing->terminal)
            return typed(typing, elsewhere);
        const TerminalStep step = typing->steps.at(typing->next);
        if (typing->held && typing->held(typing->pastes)) return typed(typing, what + " was not sent.");
        // Enter in a dialog that opened meanwhile would accept it.
        const bool dialog = hasDialog(m_session(typing->id));
        switch (step.type) {
        case TerminalStep::Type::Key:
            if (step.value == QLatin1String("enter") && typing->pasted) {
                if (!typing->waited) {
                    typing->waited = true;
                    QTimer::singleShot(m_enterDelay, this, [this, typing] { typeNext(typing); });
                    return;
                }
                // Also a dialog that is known only by the reason the agent waits for. A paste without Return may still be
                // put there: the owner reads it before it is sent.
                if (dialogOpen(typing->id)) return typed(typing, asksElse);
            }
            m_terminals->type(typing->id, keyInput(step.value));
            break;
        case TerminalStep::Type::Paste:
            if (dialog) return typed(typing, asksElse);
            typing->pasted = true;
            ++typing->pastes;
            m_terminals->type(typing->id, pasteInput(step.value));
            break;
        case TerminalStep::Type::WaitForPrompt:
            if (!typing->deadline) typing->deadline = m_clock() + m_promptLimit;
            if (atPrompt(typing->id)) break;
            if (m_clock() >= typing->deadline)
                return typed(typing, what + " was not sent. The agent did not come back to its prompt.");
            QTimer::singleShot(50, this, [this, typing] { typeNext(typing); });
            return;
        }
        ++typing->next;
    }
    typed(typing, {});
}

void QuestionsController::typed(std::shared_ptr<Typing> typing, const QString &problem)
{
    if (typing->done) {
        m_busy.remove(typing->id);
        refresh();
        return typing->done(problem);
    }
    if (!problem.isEmpty()) {
        ended(typing->id, typing->key, {ready, {}});
        report(problem, typing->id, typing->key, typing->answer);
        return;
    }
    m_drafts.remove({typing->id, typing->key});
    // A finished turn has no question that would go away.
    const auto a = ask(typing->id);
    const bool over = m_withdrawn.remove(typing->id) || typing->questionId.isEmpty() || !a || a->key != typing->key;
    ended(typing->id, typing->key, {over ? ready : QStringLiteral("sent"), {}});
    emit endedQuietly(typing->id);
}

bool QuestionsController::keepReply(const QString &id, const QString &text)
{
    const auto s = m_session(id);
    if (!s || hasEnded(*s)) return false;
    const QString key = QStringLiteral("finished");
    AnswerDraft d = draft(id, key);
    d.text = d.text.isEmpty() ? text : d.text + QLatin1Char('\n') + text;
    setDraft(d, id, key);
    return true;
}

quint64 QuestionsController::reserve(const QString &id)
{
    const quint64 terminal = m_terminals && !m_busy.contains(id) ? m_terminals->typable(id) : 0;
    if (terminal == 0) return 0;
    m_busy.insert(id);
    refresh();
    return terminal;
}

void QuestionsController::typeSteps(const QString &id, quint64 terminal, const QList<TerminalStep> &steps, std::function<void(const QString &)> done,
                                    std::function<bool(int pasted)> held)
{
    auto typing = std::make_shared<Typing>();
    typing->id = id;
    typing->terminal = terminal;
    typing->steps = steps;
    typing->done = std::move(done);
    typing->held = std::move(held);
    typeNext(typing);
}

bool QuestionsController::lineStands(const QString &id) const
{
    if (!m_terminals) return false;
    const TerminalUse use = m_terminals->use(id);
    return use.inputAt.isValid() && !use.lastWasReturn;
}

void QuestionsController::typeMessage(const QString &id, quint64 terminal, const QList<TerminalStep> &steps, quint64 seen,
                                      std::function<void(const QString &)> done)
{
    const auto pasted = std::make_shared<int>(0); // the app's own, as of the last step asked about
    const auto touched = [this, id, seen, pasted] { return inputsOf(id) != seen + quint64(*pasted); };
    if (touched()) {
        typeSteps(id, terminal, {}, [](const QString &) {}); // gives the terminal back
        done(lineStandsText());
        return;
    }
    typeSteps(id, terminal, steps,
              [touched, done](const QString &problem) { done(!problem.isEmpty() && touched() ? lineStandsText() : problem); },
              [touched, pasted](int typed) {
                  *pasted = typed;
                  return touched();
              });
}

void QuestionsController::ownerAnsweredInTerminal(const QString &id)
{
    const auto s = m_session(id);
    if (!m_supported || !s || !s->question) return;
    const Question &q = *s->question;
    // Codex's dialog is not up yet: that key answered nothing.
    if (!q.dialog.isEmpty() && !(m_terminals && showsDialog(m_terminals->screen(id), q.dialog, q.dialogCommand))) return;
    if ((q.kind != QLatin1String("permission") && q.kind != QLatin1String("plan")) || m_reported.contains(q.id)) return;
    m_reported.insert(q.id);
    // Not told, so the owner's next key tells it again.
    m_rpc(kAnswer, {{"id", id}, {"question_id", q.id}, {"answer", answer::inTerminal()}},
          [this, question = q.id](const RpcResult &r) { if (!r.ok) m_reported.remove(question); });
}

} // namespace sy
