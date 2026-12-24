// 0.1.13 of the fake Core: circles, collisions, limits (docs/api.md).
#include "fakedaemon.h"

#include <QJsonArray>

#include "client/wire.h"

using namespace sy;

void FakeDaemon::seedWatch()
{
    capabilities << "circles";
    Circles c;
    c.since = QDateTime::currentDateTimeUtc().addSecs(-24 * 60 - 5);
    c.kind = "same_error";
    c.tries = 6;
    c.changedAfterTry = 4;
    c.sample = "test upload::retry ... FAILED: port 8080 already in use";
    c.command = "cargo test upload";
    sessions["s3"].circles = c;
    QJsonArray tries;
    for (int i = 0; i < 6; ++i)
        tries << QJsonObject{{"at", c.since.addSecs(i * 240).toString(Qt::ISODate)}, {"command", c.command}, {"error", c.sample},
                             {"changed_before", i < 4}};
    circleTries["s3"] = tries;
}

void FakeDaemon::installWatch()
{
    m_server.setHandler("sessions.tell", [this](const QJsonObject &p) {
        tells << p;
        if (tellFailure) return FakeReply::error(tellFailure->first, tellFailure->second);
        if (tellDeferred) return FakeReply::defer();
        return FakeReply::ok(told(p.value("text").toString()));
    });
    m_server.setHandler("sessions.circles", [this](const QJsonObject &p) {
        if (triesDeferred) return FakeReply::defer();
        return FakeReply::ok(QJsonObject{{"tries", circleTries.value(p.value("id").toString())}});
    });
    m_server.setHandler("sessions.circles_quiet", [this](const QJsonObject &p) {
        Session s = sessions.value(p.value("id").toString());
        s.circlesQuiet = p.value("quiet").toBool();
        pushSession(s);
        return FakeReply::ok(s.toJson());
    });
}

QJsonObject FakeDaemon::told(const QString &text) const
{
    return {{"type", QJsonArray{QJsonObject{{"paste", text}}, QJsonObject{{"key", "enter"}}}}};
}
