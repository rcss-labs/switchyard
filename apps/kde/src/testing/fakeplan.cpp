// 0.1.15 of the fake Core: the plan screen (docs/api.md, "Plan"), from the fixtures Core's own tests use.
#include "fakedaemon.h"

#include <QFile>
#include <QJsonDocument>

using namespace sy;

void FakeDaemon::seedPlan(const QString &fixture)
{
    QFile file(QStringLiteral(SY_PLAN_FIXTURES "/%1.json").arg(fixture));
    if (!file.open(QIODevice::ReadOnly)) qFatal("no fixture %s", qPrintable(file.fileName()));
    plan = QJsonDocument::fromJson(file.readAll()).object();
    if (!capabilities.contains("plan")) capabilities << "plan";
}

void FakeDaemon::planChanged() { m_server.pushEvent({{"type", "plan_changed"}, {"data", QJsonObject{}}}); }

void FakeDaemon::installPlan()
{
    m_server.setHandler("plan.get", [this](const QJsonObject &) {
        if (planDeferred) return FakeReply::defer();
        if (planGetFailures > 0) {
            --planGetFailures;
            return FakeReply::error(-32004, "not now");
        }
        return FakeReply::ok(plan);
    });
    m_server.setHandler("plan.seen", [this](const QJsonObject &) {
        if (planSeenFailures > 0) {
            --planSeenFailures;
            return FakeReply::error(-32004, "not now");
        }
        plan.insert("seen_at", QDateTime::currentDateTimeUtc().toString(Qt::ISODate));
        plan.insert("changes", QJsonArray{});
        return FakeReply::ok(plan);
    });
    m_server.setHandler("plan.ask", [this](const QJsonObject &p) {
        planAsks << p;
        if (planAskFailure) return FakeReply::error(planAskFailure->first, planAskFailure->second);
        return FakeReply::ok(told(QStringLiteral("State your plan.")));
    });
    m_server.setHandler("plan.edit", [this](const QJsonObject &p) {
        planEdits << p;
        if (planEditFailure) return FakeReply::error(planEditFailure->first, planEditFailure->second);
        return FakeReply::ok(plan);
    });
}
