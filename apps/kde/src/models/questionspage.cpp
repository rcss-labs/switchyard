#include "models/agentkinds.h"
#include "models/questionspage.h"

#include <QRegularExpression>
#include <algorithm>

namespace sy {

namespace {
bool isOpen(const Session &s)
{
    // The same agents as the number on the icons, also one with no question to show (interrupted, an older Core).
    return s.state == SessionState::WaitingOnMe && !isFinishedTurn(s);
}
QDateTime askedAt(const Session &s)
{
    if (s.question && s.question->askedAt.isValid()) return s.question->askedAt;
    return s.lastEventAt.isValid() ? s.lastEventAt : s.createdAt;
}
/// What a waiting question is about, in one line: the command or file, the question.
QString aboutOf(const Session &s)
{
    const auto a = askOf(s);
    if (!a) return waitingWords(s);
    QString line;
    if (a->kind == AgentAsk::Kind::Permission) {
        const QString what = (a->detail.isEmpty() ? a->text : a->detail).simplified();
        line = what.isEmpty() ? a->title : a->title + QStringLiteral(": ") + what;
    } else if (a->kind == AgentAsk::Kind::Choice && !a->questions.isEmpty()) {
        line = a->questions.first().question;
    } else if (a->kind == AgentAsk::Kind::Message) {
        line = a->text;
    }
    line = line.simplified().left(300);
    return line.isEmpty() ? waitingWords(s) : line;
}
/// One question of one agent.
QString keyOf(const Session &s) { return s.id + '/' + (s.question ? s.question->id : QStringLiteral("terminal")); }
QString ago(const QDateTime &then, const QDateTime &now)
{
    if (!then.isValid()) return {};
    const qint64 seconds = std::max<qint64>(0, then.secsTo(now));
    if (seconds < 60) return QStringLiteral("just now");
    if (seconds < 3600) return QString("%1 min ago").arg(seconds / 60);
    if (seconds < 86400) return QString("%1 h ago").arg(seconds / 3600);
    return QString("%1 d ago").arg(seconds / 86400);
}
} // namespace

QuestionsPage::QuestionsPage(QuestionsController &answers, Sessions sessions, About about, QObject *parent)
    : QObject(parent), m_answers(answers), m_sessions(std::move(sessions)), m_about(std::move(about))
{
    m_clock = [] { return QDateTime::currentDateTimeUtc(); };
}

std::optional<Session> QuestionsPage::session(const QString &id) const
{
    for (const Session &s : m_order)
        if (s.id == id) return s;
    return std::nullopt;
}

void QuestionsPage::refresh()
{
    ++m_revision;
    QList<Session> open;
    QList<Session> done;
    for (const Session &s : m_sessions()) {
        if (isOpen(s)) open << s;
        else if (isFinishedTurn(s)) done << s;
    }
    // Skipped ones after the others, as they were skipped; else the oldest first.
    std::stable_sort(open.begin(), open.end(), [this](const Session &a, const Session &b) {
        const int sa = m_skipped.value(keyOf(a)), sb = m_skipped.value(keyOf(b));
        if (sa != sb) return sa < sb;
        return askedAt(a) != askedAt(b) ? askedAt(a) < askedAt(b) : a.id < b.id;
    });
    std::stable_sort(done.begin(), done.end(), [](const Session &a, const Session &b) { return askedAt(a) < askedAt(b); });
    m_order = open;

    // The open one stays open while it is asked, whatever else arrives.
    QString now = m_current.value("key").toString();
    const Session *current = nullptr;
    for (const Session &s : std::as_const(m_order))
        if (m_answers.ask(s.id) && m_answers.cardOf(s.id).value("key").toString() == now) current = &s;
    if (!current)
        for (const Session &s : std::as_const(m_order))
            if (!current && m_answers.ask(s.id)) current = &s;
    QVariantMap header, card;
    if (current) {
        card = m_answers.cardOf(current->id);
        header = lineOf(*current);
        header.insert("title", waitingWords(*current)); // the card shows the command itself
        header.insert("key", card.value("key"));
    }
    const bool moved = header != m_current || card != m_card;
    m_current = header;
    m_card = card;
    if (moved) emit currentChanged();

    QStringList finishedNow;
    for (const Session &s : std::as_const(done)) finishedNow << s.id;
    if (finishedNow != m_finished) {
        m_finished = finishedNow;
        emit finishedChanged();
    }
    emit changed();
}

QVariantMap QuestionsPage::lineOf(const Session &s) const
{
    const QVariantMap about = m_about(s);
    const QStringList meta{about.value("meta").toString(), ago(askedAt(s), m_clock())};
    return {{"agentId", s.id}, {"title", aboutOf(s)}, {"name", about.value("name")},
            {"meta", QStringList(meta.filter(QRegularExpression(QStringLiteral(".")))).join(QStringLiteral(" \u00b7 "))}, {"color", about.value("color")}};
}

QVariantList QuestionsPage::lines() const
{
    QVariantList out;
    for (const Session &s : m_order)
        if (s.id != m_current.value("agentId").toString()) {
            QVariantMap line = lineOf(s);
            line.insert("openOnly", !m_answers.ask(s.id));
            out << line;
        }
    return out;
}

bool QuestionsPage::openOnlyFor(const Session &s) const
{
    const auto a = askOf(s);
    if (!a || a->kind == AgentAsk::Kind::Terminal || a->kind == AgentAsk::Kind::Unknown || !agent_kinds::answersKnown(s.agent)) return true;
    // Claude's hook takes a yes, a no and choices; what is typed, and all of Codex, needs the terminal here.
    const QString answers = agent_kinds::answers(s.agent);
    const bool hook = (answers == QLatin1String("api") && a->kind == AgentAsk::Kind::Permission)
                      || (answers == QLatin1String("hook")
                          && (a->kind == AgentAsk::Kind::Permission || a->kind == AgentAsk::Kind::Plan || a->kind == AgentAsk::Kind::Choice));
    return (!hook && !m_answers.canType(s.id)) || m_answers.phase(s.id, a->key) == QLatin1String("terminalOnly");
}

bool QuestionsPage::openOnly() const
{
    const auto s = session(m_current.value("agentId").toString());
    return s && openOnlyFor(*s);
}

QVariantMap QuestionsPage::controls() const
{
    const QString id = m_current.value("agentId").toString();
    return id.isEmpty() ? QVariantMap() : m_answers.controlsOf(id);
}

QVariantList QuestionsPage::buttons() const
{
    const auto s = session(m_current.value("agentId").toString());
    const auto a = s ? askOf(*s) : std::nullopt;
    if (!a || openOnlyFor(*s)) return {};
    const bool plan = a->kind == AgentAsk::Kind::Plan;
    const QVariantList offered = m_answers.controlsOf(s->id).value("buttons").toList();
    QVariantList out;
    for (int i = 0; i < offered.size(); ++i) {
        QVariantMap button = offered[i].toMap();
        // For a plan, Y is the careful yes.
        // Yes is Y and No is N, whichever of them is offered (a partial permission offers only the No).
        button.insert("hint", plan ? (i == 1 ? "Y" : "") : (button.value("title").toString() == QLatin1String("Yes") ? "Y" : "N"));
        out << button;
    }
    // A plan can be refused here too.
    if (plan && !out.isEmpty())
        out << QVariantMap{{"title", "No"}, {"primary", false}, {"enabled", out.last().toMap().value("enabled")}, {"hint", "N"}};
    return out;
}

void QuestionsPage::click(int button, const QString &clicked)
{
    const QString id = m_current.value("agentId").toString();
    if (id.isEmpty() || (!clicked.isEmpty() && clicked != m_current.value("key").toString())) return;
    const QVariantList shown = buttons();
    if (button < 0 || button >= shown.size() || !shown[button].toMap().value("enabled").toBool()) return;
    const auto a = m_answers.ask(id);
    if (a && a->kind == AgentAsk::Kind::Plan && button == 2) m_answers.answerAgent(answer::no(), id);
    else m_answers.clickFor(id, button, clicked);
}

void QuestionsPage::press(bool yes, const QString &clicked)
{
    const QVariantList shown = buttons();
    for (int i = 0; i < shown.size(); ++i)
        if (shown[i].toMap().value("hint").toString() == QLatin1String(yes ? "Y" : "N")) return click(i, clicked);
}

void QuestionsPage::pick(int option, const QString &clicked)
{
    const QString id = m_current.value("agentId").toString();
    if (id.isEmpty() || openOnly()) return;
    const auto a = m_answers.ask(id);
    if (!a || a->questions.isEmpty()) return;
    const AnswerDraft draft = m_answers.draft(id, a->key);
    int question = 0;
    while (question + 1 < a->questions.size() && (draft.picked.contains(question) || draft.own.contains(question))) ++question;
    m_answers.pickFor(id, question, option, clicked);
}

void QuestionsPage::openLine(const QString &id)
{
    if (!session(id) || !m_answers.ask(id)) return;
    m_current = {{"key", m_answers.cardOf(id).value("key")}};
    refresh();
}

void QuestionsPage::skip()
{
    const auto s = session(m_current.value("agentId").toString());
    if (!s || m_order.size() < 2) return;
    m_skipped.insert(keyOf(*s), ++m_skips);
    m_current.clear();
    refresh();
}

QVariantMap QuestionsPage::finishedTurn(const QString &id) const
{
    for (const Session &s : m_sessions()) {
        if (s.id != id || !isFinishedTurn(s)) continue;
        QVariantMap out = lineOf(s);
        const QVariantMap card = m_answers.cardOf(id);
        out.insert("key", card.value("key"));
        out.insert("text", card.value("text"));
        out.insert("controls", m_answers.controlsOf(id));
        out.insert("openOnly", openOnlyFor(s));
        return out;
    }
    return {};
}

} // namespace sy
