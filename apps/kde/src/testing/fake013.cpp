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
    m_server.setHandler("collisions.list", [this](const QJsonObject &) {
        if (collisionsDeferred) return FakeReply::defer();
        return FakeReply::ok(collisions);
    });
    m_server.setHandler("collisions.notes", [](const QJsonObject &) { return FakeReply::ok(QJsonArray{}); });
    m_server.setHandler("collisions.diff", [this](const QJsonObject &p) {
        for (const auto &value : std::as_const(collisions)) {
            const QJsonObject card = value.toObject();
            if (card.value("id") != p.value("id")) continue;
            QJsonArray sides;
            for (const auto &side : card.value("sides").toArray())
                sides << QJsonObject{{"session_id", side.toObject().value("session_id")},
                                     {"patch", "@@ -40,3 +40,4 @@\n-    retry(1);\n+    retry(<b>3</b>);\n"}, {"cut", false}};
            return FakeReply::ok(QJsonObject{{"path", card.value("path")}, {"sides", sides}});
        }
        return FakeReply::error(-32001, "this card is gone");
    });
    m_server.setHandler("collisions.quiet", [this](const QJsonObject &p) {
        if (quietFails) return FakeReply::error(-32000, "it could not be kept");
        for (int i = 0; i < collisions.size(); ++i) {
            QJsonObject card = collisions.at(i).toObject();
            if (card.value("id") != p.value("id")) continue;
            card.insert("quiet", p.value("scope").toString() != "undo");
            collisions.replace(i, card);
        }
        m_server.pushEvent({{"type", "collisions_changed"}, {"data", QJsonObject{}}});
        return FakeReply::ok(collisions);
    });
    m_server.setHandler("limits.get", [this](const QJsonObject &) {
        if (limitsDeferred) return FakeReply::defer();
        return FakeReply::ok(limits);
    });
    m_server.setHandler("terminals.typed", [this](const QJsonObject &p) {
        typedAnswers << p;
        return FakeReply::ok(QJsonObject{});
    });
    m_server.setHandler("sessions.circles_quiet", [this](const QJsonObject &p) {
        if (quietFails) return FakeReply::error(-32000, "it could not be kept");
        Session s = sessions.value(p.value("id").toString());
        s.circlesQuiet = p.value("quiet").toBool();
        pushSession(s);
        return FakeReply::ok(s.toJson());
    });
}

void FakeDaemon::seedCollisions()
{
    capabilities << "collisions";
    const auto side = [](const QString &id, const QString &name, const QString &state, int from, int to, const QString &pull) {
        QJsonObject o{{"session_id", id}, {"name", name}, {"state", state}, {"branch", "agent/" + id},
                      {"ranges", QJsonArray{QJsonArray{from, to}}}};
        if (!pull.isEmpty()) o.insert("pull_url", pull);
        return o;
    };
    collisions = {QJsonObject{{"id", "c1"}, {"project", "switchyard"}, {"path", "src/client.rs"}, {"lines", "collide"},
                              {"sides", QJsonArray{side("s1", "Retry the upload", "review", 40, 62, "https://github.com/o/r/pull/7"),
                                                   side("s3", "Jenkins agent image", "running", 55, 55, {})}},
                              {"second", "s3"}, {"found_at", "2026-12-24T03:00:00Z"}, {"quiet", false}}};
}

void FakeDaemon::seedLimits()
{
    capabilities << "limits";
    const auto now = QDateTime::currentDateTimeUtc();
    const auto at = [&now](int seconds) { return now.addSecs(seconds).toString(Qt::ISODate); };
    const QJsonObject claude{{"agent", "claude"}, {"source", "status_line"}, {"continues_itself", false},
        {"windows", QJsonArray{
            QJsonObject{{"id", "five_hours"}, {"minutes", 300}, {"used_percent", 78}, {"resets_at", at(7200)}, {"as_of", at(0)},
                        {"full_at", at(2400)}, {"outlook", "full_before_reset"}, {"reached", false}},
            QJsonObject{{"id", "week"}, {"minutes", 10080}, {"used_percent", 41}, {"resets_at", at(3 * 86400)}, {"as_of", at(-900)},
                        {"outlook", "enough"}, {"reached", false}}}}};
    const QJsonObject codex{{"agent", "codex"}, {"source", "none"}, {"credits", true}, {"windows", QJsonArray{}}};
    limits = {{"tools", QJsonArray{claude, codex}},
              {"waiting", QJsonArray{QJsonObject{{"session_id", "s3"}, {"continues_at", at(7200)}}}},
              {"suggested_agent", "codex"}};
}

QJsonObject FakeDaemon::told(const QString &text) const
{
    return {{"type", QJsonArray{QJsonObject{{"paste", text}}, QJsonObject{{"key", "enter"}}}}};
}
