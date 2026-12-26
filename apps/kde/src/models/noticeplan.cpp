#include "models/agentkinds.h"
#include "models/noticeplan.h"

#include "models/question.h"

namespace sy {

namespace {
constexpr int kButtons = 3, kBody = 2000;
NoticeButton openButton() { return {QStringLiteral("Open"), {}}; }
} // namespace

QString buttonLabel(const QString &text) { return QString(text).replace(QLatin1Char('&'), QChar(0xFF06)).simplified(); }

bool stillAsked(const std::optional<Session> &session, const QString &questionId)
{
    if (!session) return false;
    if (questionId.isEmpty()) return isFinishedTurn(*session);
    return session->state == SessionState::WaitingOnMe && session->question && session->question->id == questionId;
}

QJsonObject replyAnswer(const Session &session, const QString &text)
{
    const QString plain = plainAnswer(text);
    if (session.question && session.question->kind == QLatin1String("choice") && !session.question->questions.isEmpty())
        return answer::choices({{session.question->questions.first().question, plain}});
    return answer::text(plain);
}

NoticePlan noticePlan(const std::optional<Session> &session, const QString &questionId, const QString &body, bool canType)
{
    NoticePlan plan;
    plan.body = body;
    // A question that is not the one the notice was made for: nothing is offered.
    if (!stillAsked(session, questionId)) return plan;
    plan.questionId = questionId;
    plan.stays = !questionId.isEmpty();
    const Question *q = session->question ? &*session->question : nullptr;
    if (q) {
        const QString what = q->kind == QLatin1String("permission") ? q->title + QStringLiteral(": ") + (q->detail.isEmpty() ? q->text : q->detail)
                           : q->kind == QLatin1String("plan") ? q->title + QLatin1Char('\n') + q->text : q->text;
        if (!what.trimmed().isEmpty()) plan.body = what.size() > kBody ? what.left(kBody) + QChar(0x2026) : what;
        if (q->kind == QLatin1String("permission") && q->incomplete) plan.body += QStringLiteral("\nAnswer Yes in the terminal.");
        else if (q->kind == QLatin1String("permission") && !q->brief) plan.body += QStringLiteral("\nOpen Switchyard to answer Yes.");
    }
    if (!agent_kinds::answersKnown(session->agent)) {
        plan.buttons = {openButton()};
        return plan;
    }
    // Without the terminal here, only what Claude's hook takes (a yes, a no, a choice), or what is posted to a server.
    const QString answers = agent_kinds::answers(session->agent);
    const bool api = answers == QLatin1String("api");
    const bool hook = q && ((api && q->kind == QLatin1String("permission"))
                            || (answers == QLatin1String("hook")
                                && (q->kind == QLatin1String("permission") || q->kind == QLatin1String("plan")
                                    || (q->kind == QLatin1String("choice") && q->questions.size() == 1 && !q->questions.first().multi))));
    if (!canType && !hook) {
        plan.buttons = {openButton()};
        return plan;
    }
    if (!q) {
        plan.reply = true;
        return plan;
    }
    if (q->kind == QLatin1String("permission") && (q->incomplete || !q->brief)) {
        plan.buttons = {{QStringLiteral("No"), answer::no()}, openButton()};
        plan.reply = false;
    } else if (q->kind == QLatin1String("permission") || q->kind == QLatin1String("plan")) {
        plan.buttons = {{QStringLiteral("Yes"), answer::yes()}, {QStringLiteral("No"), answer::no()}};
        plan.reply = canType && !api;
    } else if (q->kind == QLatin1String("message")) {
        plan.reply = true;
    } else if (q->kind == QLatin1String("choice") && q->questions.size() == 1 && !q->questions.first().multi) {
        const ChoiceQuestion &one = q->questions.first();
        const bool all = one.options.size() <= kButtons;
        for (int i = 0; i < one.options.size() && i < (all ? kButtons : kButtons - 1); ++i)
            plan.buttons << NoticeButton{buttonLabel(one.options[i].label), answer::choices({{one.question, one.options[i].label}})};
        if (!all) plan.buttons << openButton();
        plan.reply = canType && plan.buttons.size() < kButtons; // a field's button is one of the three
    }
    return plan;
}

} // namespace sy
