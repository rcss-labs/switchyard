// The calendar and the hold in the fake Core (docs/api.md, "Calendar and held notifications"): invented people and
// meetings from the fixtures of crates/proto, and no Google anywhere.
#include "fakedaemon.h"

#include <QDateTime>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QTimer>

#include "client/wire.h"

namespace {
QJsonObject fixture(const char *name)
{
    QFile file(QStringLiteral(SY_PROTO_FIXTURES) + "/" + QLatin1String(name));
    if (!file.open(QIODevice::ReadOnly)) return {};
    return QJsonDocument::fromJson(file.readAll()).object();
}
QString inMinutes(int minutes)
{
    // Half a minute more, so that the app's own count says the number that was asked for.
    return QDateTime::currentDateTimeUtc().addSecs(minutes * 60 + 30).toString(Qt::ISODate);
}
}

void FakeDaemon::installCalendar()
{
    const auto refused = [this](const char *capability) { return !capabilities.contains(QLatin1String(capability)); };
    const auto unknown = [] { return FakeReply::error(sy::error_code::MethodNotFound, "unknown method"); };
    m_server.setHandler("calendar.accounts", [=, this](const QJsonObject &) {
        return refused("calendar") ? unknown() : FakeReply::ok(calendarAccounts);
    });
    m_server.setHandler("calendar.now", [=, this](const QJsonObject &) {
        return refused("calendar") ? unknown() : FakeReply::ok(calendarNow);
    });
    m_server.setHandler("calendar.set_client", [=, this](const QJsonObject &p) {
        if (refused("calendar")) return unknown();
        calendarClients << p;
        if (calendarAccounts.value("sign_in").toObject().value("state").toString() == "waiting")
            return FakeReply::error(sy::error_code::Conflict, "A sign-in is waiting.");
        if (calendarClientFailure) return FakeReply::error(calendarClientFailure->first, calendarClientFailure->second);
        if (calendarClientDeferred) return FakeReply::defer();
        const QString id = p.value("client_id").toString();
        if (id.isEmpty()) calendarAccounts = {{"accounts", QJsonArray()}};
        else calendarAccounts.insert("client_id", id);
        calendarChanged();
        return FakeReply::ok(calendarAccounts);
    });
    m_server.setHandler("calendar.sign_in", [=, this](const QJsonObject &) {
        if (refused("calendar")) return unknown();
        if (calendarAccounts.value("client_id").toString().isEmpty())
            return FakeReply::error(sy::error_code::NotFound, "Enter a client first.");
        calendarAccounts.insert("sign_in", QJsonObject{{"state", "waiting"}});
        signInLink = m_server.callerSocket();
        connect(signInLink, &QLocalSocket::disconnected, this, [this, link = signInLink.data()] {
            ++calendarSignInsClosed;
            const bool waiting = calendarAccounts.value("sign_in").toObject().value("state").toString() == "waiting";
            if (!waiting || signInLink != link) return;
            ++calendarCancelled;
            if (calendarSignInEndsLate) return;
            calendarAccounts.remove("sign_in");
            calendarChanged();
        });
        QTimer::singleShot(0, this, [this] { calendarChanged(); });
        return FakeReply::ok(QJsonObject{{"url", calendarSignInUrl}});
    });
    m_server.setHandler("calendar.remove_account", [=, this](const QJsonObject &p) {
        if (refused("calendar")) return unknown();
        QJsonArray accounts;
        for (const auto &a : calendarAccounts.value("accounts").toArray())
            if (a.toObject().value("account") != p.value("account")) accounts << a;
        calendarAccounts.insert("accounts", accounts);
        calendarChanged();
        return FakeReply::ok(calendarAccounts);
    });
    m_server.setHandler("hold.get", [=, this](const QJsonObject &) {
        return refused("hold") ? unknown() : FakeReply::ok(holdState);
    });
    m_server.setHandler("hold.start", [=, this](const QJsonObject &p) {
        if (refused("hold")) return unknown();
        holdStarts << p.value("minutes").toInt();
        holdByHand(p.value("minutes").toInt(), holdState.value("held").toInt());
        return FakeReply::ok(holdState);
    });
    m_server.setHandler("hold.release", [=, this](const QJsonObject &) {
        if (refused("hold")) return unknown();
        holdOff();
        return FakeReply::ok(holdState);
    });
}

void FakeDaemon::seedCalendar()
{
    calendarAccounts = fixture("calendar_accounts.json");
    calendarAccounts.remove("sign_in");
    calendarNow = {};
    holdState = {{"on", false}, {"held", 0}};
    QJsonObject stored = settings.toJson();
    stored.insert("calendar", QJsonObject{{"hold", true}, {"without_guests", false}, {"focus_time", false},
                                          {"before_minutes", 10}, {"calendars", QJsonArray()}});
    settings = sy::Settings::fromJson(stored);
    for (const char *capability : {"calendar", "hold"})
        if (!capabilities.contains(QLatin1String(capability))) capabilities << QLatin1String(capability);
}

void FakeDaemon::calendarWithoutClient()
{
    calendarAccounts = {{"accounts", QJsonArray()}};
    calendarChanged();
}

void FakeDaemon::calendarFree(int minutes)
{
    QJsonObject next = fixture("calendar_now.json").value("next").toObject();
    next.insert("start", inMinutes(minutes));
    next.insert("end", inMinutes(minutes + 30));
    calendarNow = {{"next", next}, {"free_minutes", minutes}};
    calendarChanged();
}

void FakeDaemon::calendarInMeeting(int held)
{
    QJsonObject meeting = fixture("calendar_now.json").value("meeting").toObject();
    meeting.insert("until", inMinutes(20));
    calendarNow = {{"meeting", meeting}};
    holdState = fixture("hold.json");
    holdState.insert("until", meeting.value("until"));
    holdState.insert("held", held);
    calendarChanged();
    holdChanged();
}

void FakeDaemon::calendarProblem()
{
    calendarNow = {{"problem", fixture("calendar_now.json").value("problem")}};
    calendarChanged();
}

void FakeDaemon::holdByHand(int minutes, int held)
{
    holdState = {{"on", true}, {"reason", "manual"}, {"until", inMinutes(minutes)}, {"held", held}};
    holdChanged();
}

void FakeDaemon::holdOff()
{
    holdState = {{"on", false}, {"held", 0}};
    holdChanged();
}

void FakeDaemon::endSignIn(const QString &problem)
{
    if (problem.isEmpty()) calendarAccounts.remove("sign_in");
    else calendarAccounts.insert("sign_in", QJsonObject{{"state", "failed"}, {"problem", problem}});
    calendarChanged();
}

void FakeDaemon::calendarChanged()
{
    m_server.pushEvent({{"type", "calendar_changed"}, {"data", QJsonObject()}});
}

void FakeDaemon::holdChanged()
{
    m_server.pushEvent({{"type", "hold_changed"}, {"data", QJsonObject()}});
}
