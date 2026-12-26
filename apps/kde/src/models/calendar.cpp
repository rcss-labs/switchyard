#include "calendar.h"

#include <QJsonArray>
#include <QJsonDocument>
#include <QLocalSocket>
#include <QUrl>

#include "client/oneshotcall.h"

namespace sy {

/// `calendar.sign_in` on a connection of its own, which stays open: closing it is how Core is told to stop waiting.
class SignInLink : public QObject {
    Q_OBJECT
public:
    explicit SignInLink(const QString &socketPath)
    {
        connect(&m_socket, &QLocalSocket::connected, this, [this] {
            m_socket.write("{\"id\":1,\"jsonrpc\":\"2.0\",\"method\":\"calendar.sign_in\",\"params\":{}}\n");
        });
        connect(&m_socket, &QLocalSocket::readyRead, this, &SignInLink::read);
        connect(&m_socket, &QLocalSocket::disconnected, this, [this] { end(); });
        connect(&m_socket, &QLocalSocket::errorOccurred, this, [this] { end(); });
        m_timer.setSingleShot(true);
        connect(&m_timer, &QTimer::timeout, this, [this] { end(); });
        m_timer.start(30000);
        // On the next turn of the loop, so that a failure to connect reaches a receiver that is connected by then.
        QTimer::singleShot(0, this, [this, socketPath] { m_socket.connectToServer(socketPath); });
    }
    ~SignInLink() override { close(); }
    void close()
    {
        m_timer.stop();
        m_socket.disconnect(this);
        m_socket.abort();
    }

signals:
    void answered(const sy::RpcResult &result);
    void ended();

private:
    void read()
    {
        m_buffer += m_socket.readAll();
        for (qsizetype newline; !m_answered && (newline = m_buffer.indexOf('\n')) >= 0;) {
            const QJsonObject message = QJsonDocument::fromJson(m_buffer.left(newline)).object();
            m_buffer.remove(0, newline + 1);
            if (message.value("id").toInt() != 1) continue;
            m_answered = true;
            m_timer.stop();
            RpcResult result;
            result.ok = message.contains("result");
            result.result = message.value("result");
            if (!result.ok) result.errorMessage = message.value("error").toObject().value("message").toString();
            Q_EMIT answered(result);
        }
    }
    void end()
    {
        close();
        if (!m_answered) {
            RpcResult result;
            result.errorMessage = QStringLiteral("Could not reach Switchyard Core for the sign-in");
            m_answered = true;
            Q_EMIT answered(result);
        } else {
            Q_EMIT ended();
        }
    }
    QLocalSocket m_socket;
    QTimer m_timer;
    QByteArray m_buffer;
    bool m_answered = false;
};

namespace {

QDateTime timeOf(const QJsonObject &o, const char *key)
{
    return QDateTime::fromString(o.value(QLatin1String(key)).toString(), Qt::ISODate);
}
QString clockWords(const QDateTime &time) { return time.toLocalTime().toString(QStringLiteral("HH:mm")); }
bool isHttps(const QString &text)
{
    const QUrl url(text, QUrl::StrictMode);
    return url.isValid() && url.scheme() == QLatin1String("https") && !url.host().isEmpty();
}
QString count(qint64 n, const char *one, const char *many) { return QString::number(n) + ' ' + QLatin1String(n == 1 ? one : many); }

/// `Settings.calendar` with every field: a stored setting without one means its default.
QJsonObject complete(const QJsonObject &stored)
{
    QJsonObject out{{"hold", true}, {"without_guests", false}, {"focus_time", false}, {"before_minutes", 10}, {"calendars", QJsonArray()}};
    for (auto it = stored.begin(); it != stored.end(); ++it) out.insert(it.key(), it.value());
    return out;
}

} // namespace

CalendarAccounts CalendarAccounts::fromJson(const QJsonObject &o)
{
    CalendarAccounts a;
    a.clientId = o.value("client_id").toString();
    const QJsonObject signIn = o.value("sign_in").toObject();
    a.signInState = signIn.value("state").toString();
    a.signInProblem = signIn.value("problem").toString();
    for (const auto &value : o.value("accounts").toArray()) {
        const QJsonObject entry = value.toObject();
        CalendarAccount account{entry.value("account").toString(), entry.value("state").toString(), entry.value("problem").toString(), {}};
        for (const auto &c : entry.value("calendars").toArray()) {
            const QJsonObject calendar = c.toObject();
            account.calendars << CalendarEntry{calendar.value("id").toString(), calendar.value("name").toString(),
                                               calendar.value("primary").toBool(), calendar.value("on").toBool()};
        }
        a.accounts << account;
    }
    return a;
}

CalendarNow CalendarNow::fromJson(const QJsonObject &o)
{
    CalendarNow now;
    now.problem = o.value("problem").toString();
    if (const QJsonObject next = o.value("next").toObject(); timeOf(next, "start").isValid())
        now.next = Next{next.value("title").toString(), next.value("join_url").toString(), timeOf(next, "start"), timeOf(next, "end")};
    if (const QJsonObject meeting = o.value("meeting").toObject(); timeOf(meeting, "until").isValid())
        now.meeting = Meeting{meeting.value("title").toString(), timeOf(meeting, "until")};
    return now;
}

RowText rowText(const CalendarNow &now, const HoldState &hold, const QDateTime &clock)
{
    // What is over by this clock is not said: Core's event for it may not be here yet.
    const bool meeting = now.meeting && now.meeting->until > clock;
    const auto inMeeting = [&] {
        return QStringLiteral("In a meeting until ") + clockWords(now.meeting->until) + QStringLiteral(": ") + now.meeting->title;
    };
    const QString dot = QStringLiteral(" \u00b7 ");
    if (hold.on) {
        QString text;
        if (hold.reason == QLatin1String("meeting") && meeting)
            text = inMeeting() + dot + (hold.held > 0 ? count(hold.held, "notification held", "notifications held")
                                                      : QStringLiteral("notifications are held"));
        else
            text = QStringLiteral("Notifications are held until ") + clockWords(hold.until)
                + (hold.held > 0 ? dot + QString::number(hold.held) + QStringLiteral(" held") : QString());
        return {text, QStringLiteral("Show them now"), QStringLiteral("release")};
    }
    if (!now.problem.isEmpty())
        return {QStringLiteral("Google Calendar: ") + now.problem, QStringLiteral("Settings"), QStringLiteral("settings")};
    if (meeting) return {inMeeting(), {}, {}};
    if (!now.next || now.next->end <= clock) return {};
    const qint64 free = qMax<qint64>(0, clock.secsTo(now.next->start)) / 60;
    const QString head = free == 0 ? QStringLiteral("Now") : QStringLiteral("Free for ") + count(free, "minute", "minutes");
    RowText row{head + dot + now.next->title + QStringLiteral(" at ") + clockWords(now.next->start) + QStringLiteral(" (")
                    + QString::number(now.next->start.secsTo(now.next->end) / 60) + QStringLiteral(" min)"), {}, {}};
    if (isHttps(now.next->joinUrl)) {
        row.button = QStringLiteral("Join");
        row.action = QStringLiteral("join");
    }
    return row;
}

bool mayOpenSignIn(const QString &url)
{
    if (!url.startsWith(QLatin1String("https://accounts.google.com/")) && !url.startsWith(QLatin1String("http://127.0.0.1:")))
        return false;
    // "http://127.0.0.1:80@somewhere.else/" begins right and goes elsewhere.
    const QUrl parsed(url);
    return parsed.isValid() && parsed.userInfo().isEmpty()
        && (parsed.host() == QLatin1String("accounts.google.com") || parsed.host() == QLatin1String("127.0.0.1"));
}

Calendar::Calendar(Call call, std::function<QString()> socketPath, Hold *hold, QObject *parent)
    : QObject(parent), m_call(std::move(call)), m_socketPath(std::move(socketPath)), m_hold(hold)
{
    // No event comes for a minute that passed (docs/api.md): at least every 30 seconds.
    m_timer.setInterval(10000);
    connect(&m_timer, &QTimer::timeout, this, &Calendar::chooseRow);
    m_timer.start();
    connect(m_hold, &Hold::changed, this, &Calendar::chooseRow);
}

Calendar::~Calendar() = default;

void Calendar::setClock(std::function<QDateTime()> clock, int everyMs)
{
    m_clock = std::move(clock);
    m_timer.start(everyMs);
    chooseRow();
}

void Calendar::setSupported(bool supported)
{
    const bool was = m_supported;
    m_supported = supported;
    if (!supported) {
        dropLink();
        m_sending.reset();
        m_accounts = {};
        m_now = {};
        m_failure.clear();
        m_edits.clear();
        m_inFlight = m_asking = 0;
        m_again = false;
        ++m_listing; // an answer on its way is not taken
    }
    if (was != supported) Q_EMIT changed();
    chooseRow();
    if (supported) refresh();
}

void Calendar::refresh()
{
    if (!m_supported) return;
    if (m_asking > 0) {
        m_again = true;
        return;
    }
    m_asking = 2;
    const quint64 number = ++m_listing;
    const auto done = [this] {
        if (--m_asking == 0 && std::exchange(m_again, false)) refresh();
    };
    m_call(QStringLiteral("calendar.accounts"), {}, [this, number, done](const RpcResult &r) {
        if (number != m_listing) return;
        if (r.ok) {
            m_accounts = CalendarAccounts::fromJson(r.result.toObject());
            if (m_link && m_answered && number > m_answeredAt && m_accounts.signInState != QLatin1String("waiting")) dropLink();
            Q_EMIT changed();
        }
        done();
    });
    m_call(QStringLiteral("calendar.now"), {}, [this, number, done](const RpcResult &r) {
        if (number != m_listing) return;
        if (r.ok) {
            m_now = CalendarNow::fromJson(r.result.toObject());
            chooseRow();
        }
        done();
    });
}

void Calendar::chooseRow()
{
    const RowText row = rowText(m_now, m_hold->state(), m_clock());
    const QVariantMap next{{"text", row.text}, {"button", row.button}, {"action", row.action}};
    if (next == m_row) return;
    m_row = next;
    Q_EMIT rowChanged();
}

void Calendar::actOnRow()
{
    const QString action = m_row.value("action").toString();
    if (action == QLatin1String("release")) m_hold->release();
    else if (action == QLatin1String("join") && m_now.next && isHttps(m_now.next->joinUrl)) Q_EMIT openRequested(m_now.next->joinUrl);
}

bool Calendar::connected() const
{
    for (const CalendarAccount &account : m_accounts.accounts)
        if (account.state == QLatin1String("connected")) return true;
    return false;
}

bool Calendar::waiting() const { return m_link != nullptr || m_accounts.signInState == QLatin1String("waiting"); }

QVariantList Calendar::accounts() const
{
    const QJsonArray choices = setting().value("calendars").toArray();
    const auto chosen = [&](const QString &account, const CalendarEntry &calendar) {
        for (const auto &value : choices) {
            const QJsonObject choice = value.toObject();
            if (choice.value("account").toString() == account && choice.value("id").toString() == calendar.id)
                return choice.value("on").toBool();
        }
        return calendar.on;
    };
    QVariantList out;
    for (const CalendarAccount &account : m_accounts.accounts) {
        QVariantList calendars;
        for (const CalendarEntry &calendar : account.calendars)
            calendars << QVariantMap{{"id", calendar.id}, {"name", calendar.name}, {"on", chosen(account.account, calendar)}};
        const bool refused = account.state == QLatin1String("refused");
        out << QVariantMap{{"account", account.account}, {"refused", refused},
                           {"stateText", refused ? QStringLiteral("Sign in again")
                                                 : account.state == QLatin1String("connected") ? QStringLiteral("Connected")
                                                                                               : QStringLiteral("Not reachable")},
                           {"connected", account.state == QLatin1String("connected")},
                           {"problem", account.problem}, {"calendars", calendars}};
    }
    return out;
}

// ---- the client and the accounts

void Calendar::sendClient(const QString &id, const QString &secret)
{
    m_failure.clear();
    QJsonObject params{{"client_id", id}};
    if (!secret.isEmpty()) params.insert("secret", secret);
    // A connection of its own, which wipes what it sent.
    m_sending = std::make_unique<OneShotCall>(m_socketPath(), QStringLiteral("calendar.set_client"), params, 30000);
    connect(m_sending.get(), &OneShotCall::done, this, [this](const RpcResult &r) {
        m_sending.release()->deleteLater();
        if (r.ok) {
            m_accounts = CalendarAccounts::fromJson(r.result.toObject());
            Q_EMIT clientSaved();
            refresh();
        } else {
            m_failure = r.errorMessage;
        }
        Q_EMIT changed();
    });
    Q_EMIT changed();
}

void Calendar::setClient(const QString &id, const QString &secret)
{
    if (!id.trimmed().isEmpty()) sendClient(id.trimmed(), secret.trimmed());
}

void Calendar::disconnectCalendar()
{
    dropLink();
    sendClient(QString(), QString());
}

void Calendar::removeAccount(const QString &account)
{
    m_failure.clear();
    m_call(QStringLiteral("calendar.remove_account"), {{"account", account}}, [this](const RpcResult &r) {
        if (r.ok) refresh();
        else m_failure = r.errorMessage;
        Q_EMIT changed();
    });
}

void Calendar::dropLink()
{
    if (!m_link) return;
    m_link->disconnect(this);
    m_link->close();
    m_link.release()->deleteLater();
    m_answered = false;
}

void Calendar::signIn()
{
    if (!m_supported) return;
    dropLink();
    m_failure.clear();
    m_link = std::make_unique<SignInLink>(m_socketPath());
    connect(m_link.get(), &SignInLink::answered, this, [this](const RpcResult &r) {
        const QString url = r.result.toObject().value("url").toString();
        if (!r.ok || !mayOpenSignIn(url)) {
            m_failure = r.ok ? QStringLiteral("The sign-in address is not Google's, so it was not opened.") : r.errorMessage;
            dropLink();
        } else {
            m_answered = true;
            m_answeredAt = m_listing;
            Q_EMIT openRequested(url);
            refresh();
        }
        Q_EMIT changed();
    });
    connect(m_link.get(), &SignInLink::ended, this, [this] {
        dropLink();
        refresh();
        Q_EMIT changed();
    });
    Q_EMIT changed();
}

void Calendar::cancelSignIn()
{
    if (!m_link) return;
    dropLink();
    m_accounts.signInState.clear();
    Q_EMIT changed();
    refresh();
}

// ---- the settings

void Calendar::setSettings(const QJsonObject &calendar)
{
    if (calendar == m_stored) return;
    m_stored = calendar;
    Q_EMIT changed();
}

QJsonObject Calendar::setting() const
{
    QJsonObject out = complete(m_stored);
    for (const Edit &change : m_edits) change(out);
    return out;
}

QVariantMap Calendar::switches() const
{
    const QJsonObject s = setting();
    const int before = s.value("before_minutes").toInt();
    return {{"hold", s.value("hold").toBool()}, {"without_guests", s.value("without_guests").toBool()},
            {"focus_time", s.value("focus_time").toBool()}, {"before", before > 0}, {"minutes", before > 0 ? before : 10}};
}

void Calendar::setSwitch(const QString &name, bool on)
{
    if (name == QLatin1String("before")) edit([on](QJsonObject &s) { s.insert("before_minutes", on ? 10 : 0); });
    else edit([name, on](QJsonObject &s) { s.insert(name, on); });
}

void Calendar::setCalendarOn(const QString &account, const QString &id, bool on)
{
    edit([account, id, on](QJsonObject &s) {
        QJsonArray choices = s.value("calendars").toArray();
        const QJsonObject mine{{"account", account}, {"id", id}, {"on", on}};
        qsizetype at = 0;
        while (at < choices.size() && (choices.at(at).toObject().value("account").toString() != account
                                       || choices.at(at).toObject().value("id").toString() != id))
            ++at;
        if (at < choices.size()) choices.replace(at, mine);
        else choices.append(mine);
        s.insert("calendars", choices);
    });
}

void Calendar::edit(const Edit &change)
{
    // Without the capability no `calendar` setting is sent.
    if (!m_supported) return;
    m_failure.clear();
    m_edits << change;
    Q_EMIT changed();
    save();
}

// `settings.save` replaces `calendar` whole: it is read anew, changed, and sent whole. One save at a time.
void Calendar::save()
{
    if (m_inFlight > 0 || m_edits.isEmpty()) return;
    m_inFlight = m_edits.size();
    const auto done = [this](const QString &failure) {
        m_edits.remove(0, qMin(m_inFlight, m_edits.size()));
        m_inFlight = 0;
        if (!failure.isEmpty()) m_failure = failure;
        Q_EMIT changed();
        save();
    };
    m_call(QStringLiteral("settings.get"), {}, [this, done](const RpcResult &got) {
        if (!m_supported) return;
        if (!got.ok) return done(got.errorMessage);
        QJsonObject all = got.result.toObject();
        QJsonObject calendar = complete(all.value("calendar").toObject());
        for (qsizetype i = 0; i < m_inFlight; ++i) m_edits.at(i)(calendar);
        all.insert("calendar", calendar);
        m_call(QStringLiteral("settings.save"), {{"settings", all}}, [this, done](const RpcResult &r) {
            if (!m_supported) return;
            if (r.ok) m_stored = r.result.toObject().value("calendar").toObject();
            done(r.ok ? QString() : r.errorMessage);
        });
    });
}

} // namespace sy

#include "calendar.moc"
