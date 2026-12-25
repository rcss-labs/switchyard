#include "connectors.h"

#include <QHostAddress>
#include <QJsonArray>
#include <QLocale>

#include "client/wire.h"

namespace sy::connectors {

namespace {
bool in(const QString &service, const char *name) { return service == QLatin1String(name); }
const QStringList kSources{"jira", "github", "slack", "yumdrake"};

/// Default-ignorable characters that are neither white space nor a control or format character.
bool ignorable(char32_t c)
{
    return c == 0x034F || (c >= 0x115F && c <= 0x1160) || (c >= 0x17B4 && c <= 0x17B5) || (c >= 0x180B && c <= 0x180F)
        || c == 0x3164 || (c >= 0xFE00 && c <= 0xFE0F) || c == 0xFFA0 || (c >= 0xE0000 && c <= 0xE0FFF);
}

/// A scope of `missing` in plain words, with its name.
QString permission(const QString &scope)
{
    if (scope == QLatin1String("view_logs")) return QStringLiteral("run logs (view_logs)");
    if (scope == QLatin1String("repo")) return QStringLiteral("your private repositories (repo)");
    if (scope == QLatin1String("search:read")) return QStringLiteral("your mentions (search:read)");
    if (scope == QLatin1String("todos:read")) return QStringLiteral("your saved items (todos:read)");
    if (scope == QLatin1String("reactions:read")) return QStringLiteral("your reactions (reactions:read)");
    if (scope == QLatin1String("channels:history")) return QStringLiteral("messages in public channels (channels:history)");
    if (scope == QLatin1String("groups:history")) return QStringLiteral("messages in private channels (groups:history)");
    if (scope == QLatin1String("im:history")) return QStringLiteral("direct messages (im:history)");
    if (scope == QLatin1String("mpim:history")) return QStringLiteral("group messages (mpim:history)");
    if (scope == QLatin1String("users:read")) return QStringLiteral("people's names (users:read)");
    return scope;
}

QString joined(const QStringList &parts)
{
    if (parts.size() < 2) return parts.join(QString());
    return parts.mid(0, parts.size() - 1).join(QStringLiteral(", ")) + QStringLiteral(" and ") + parts.last();
}

QString shortTime(const QDateTime &when, const QDateTime &now, const QTimeZone &zone)
{
    const QDateTime there = when.toTimeZone(zone);
    return QLocale::c().toString(there, there.date() == now.toTimeZone(zone).date() ? QStringLiteral("HH:mm") : QStringLiteral("d MMM, HH:mm"));
}

std::optional<State> stateOf(const QString &wire)
{
    if (wire == QLatin1String("not_set")) return State::NotSet;
    if (wire == QLatin1String("connected")) return State::Connected;
    if (wire == QLatin1String("refused")) return State::Refused;
    if (wire == QLatin1String("incomplete")) return State::Incomplete;
    if (wire == QLatin1String("unreachable")) return State::Unreachable;
    return State::Unchecked; // a state of a newer Core says nothing about whether it works
}
} // namespace

Status Status::fromJson(const QJsonObject &o)
{
    Status s;
    s.name = o.value("name").toString();
    s.configured = o.value("is_set").toBool();
    if (o.value("state").isString()) s.state = stateOf(o.value("state").toString());
    s.account = o.value("account").toString();
    s.place = o.value("place").toString();
    s.problem = o.value("problem").toString();
    for (const auto &m : o.value("missing").toArray()) s.missing << m.toString();
    s.checkedAt = QDateTime::fromString(o.value("checked_at").toString(), Qt::ISODateWithMs);
    s.workedAt = QDateTime::fromString(o.value("worked_at").toString(), Qt::ISODateWithMs);
    s.access = o.value("access").toString();
    s.note = o.value("note").toString();
    s.cliMissing = o.value("cli_missing").toBool();
    return s;
}

QStringList services() { return {"jira", "github", "slack", "onepassword", "yumdrake", "yumdrake_agents"}; }

QString loginName(const QString &service)
{
    if (in(service, "yumdrake")) return QStringLiteral("Inbox");
    if (in(service, "yumdrake_agents")) return QStringLiteral("Agents");
    return {};
}

QString yumdrakeServer(const QString &pasted)
{
    QString text = cleanToken(pasted);
    if (text.isEmpty()) return {};
    if (!text.contains(QLatin1String("://"))) text.prepend(QLatin1String("https://"));
    const QUrl url(text);
    const QString scheme = url.scheme().toLower(), host = url.host().toLower();
    if (!url.isValid() || host.isEmpty()) return {};
    const bool loopback = host == QLatin1String("localhost") || QHostAddress(host).isLoopback();
    if (scheme != QLatin1String("https") && !(scheme == QLatin1String("http") && loopback)) return {};
    QString server = scheme + "://" + (host.contains(':') ? '[' + host + ']' : host);
    const int port = url.port();
    if (port >= 0 && port != (scheme == QLatin1String("https") ? 443 : 80)) server += ':' + QString::number(port);
    return server;
}

QString yumdrakeReleases() { return QStringLiteral("https://github.com/rcss-labs/yumdrake/releases"); }

QString title(const QString &service)
{
    if (in(service, "jira")) return QStringLiteral("Jira");
    if (in(service, "github")) return QStringLiteral("GitHub");
    if (in(service, "slack")) return QStringLiteral("Slack");
    if (in(service, "onepassword")) return QStringLiteral("1Password");
    if (!loginName(service).isEmpty()) return QStringLiteral("Yumdrake");
    return service;
}

bool isSource(const QString &service) { return kSources.contains(service); }

QStringList fields(const QString &service)
{
    if (in(service, "jira")) return {"site", "email", "token"};
    if (in(service, "yumdrake")) return {"site", "token", "agents_token"};
    return {"token"};
}

QString fieldOf(const QString &service, const QString &sent) { return fields(service).contains(sent) ? sent : QStringLiteral("token"); }

QUrl tokenPage(const QString &service)
{
    if (in(service, "jira")) return QUrl(QStringLiteral("https://id.atlassian.com/manage-profile/security/api-tokens"));
    if (in(service, "github")) return QUrl(QStringLiteral("https://github.com/settings/tokens/new?description=Switchyard&scopes=repo"));
    if (in(service, "onepassword")) return QUrl(QStringLiteral("https://developer.1password.com/docs/service-accounts/get-started"));
    // A Slack app with the user scopes intake needs (docs/slack.md).
    const QByteArray manifest =
        "display_information:\n  name: Switchyard\noauth_config:\n  scopes:\n    user:\n      - reactions:read\n"
        "      - channels:history\n      - groups:history\n      - im:history\n      - mpim:history\n      - users:read\n"
        "      - channels:read\n      - groups:read\n      - chat:write\n";
    return QUrl::fromEncoded("https://api.slack.com/apps?new_app=1&manifest_yaml=" + manifest.toPercentEncoding(), QUrl::StrictMode);
}

QString tokenPageTitle(const QString &service)
{
    if (in(service, "jira")) return QStringLiteral("Create an API token");
    if (in(service, "github")) return QStringLiteral("Create a token");
    if (in(service, "slack")) return QStringLiteral("Create the Slack app");
    if (!loginName(service).isEmpty()) return QStringLiteral("Open the token page");
    return QStringLiteral("How to create a service account");
}

QString permissions(const QString &service)
{
    if (in(service, "jira")) return QStringLiteral("Choose \"Create API token\", not the one with scopes. It can do what your account can.");
    if (in(service, "github")) return QStringLiteral("Needs the repo scope.");
    if (in(service, "slack"))
        return QStringLiteral("Needs reactions:read, users:read, the four history scopes (channels, groups, im, mpim) and chat:write; channels:read and groups:read add channel names. Choose \"Install to workspace\", then copy the User OAuth Token.");
    if (in(service, "yumdrake"))
        return QStringLiteral("Your own read-only token. Allow view_logs, so that an agent you start on a run gets its log.");
    if (in(service, "yumdrake_agents"))
        return QStringLiteral("A token of a service user. A global admin of Yumdrake creates it. Start with read-only.");
    return QStringLiteral("A service account that may read the vaults your credentials are in.");
}

namespace {
/// The card of one login, before it is said whose it is.
Card plainCard(const QString &service, const Status &status, const QDateTime &now, const QTimeZone &zone)
{
    const State state = status.state.value_or(status.configured ? State::Unchecked : State::NotSet);
    const QString name = title(service);
    switch (state) {
    case State::NotSet:
        return {"empty", "Not connected", {"connect"}, {}};
    case State::Connected: {
        QString words = QStringLiteral("Connected");
        if (!status.account.isEmpty()) words += " as " + status.account;
        if (!status.place.isEmpty() && loginName(service).isEmpty()) words += QString::fromUtf8(" \u00b7 ") + status.place;
        Card c{"filled", words, {"edit", "disconnect"}, {}};
        // Signed in, and still nothing arrives.
        if (in(service, "jira") && !status.problem.isEmpty()) {
            c.shape = "warning";
            c.note = "Jira does not accept the query: " + status.problem;
        }
        return c;
    }
    case State::Refused:
        return {"warning", status.problem.isEmpty() ? name + " no longer accepts this token." : status.problem, {"replace", "disconnect"}, {}};
    case State::Incomplete: {
        const QString who = status.account.isEmpty() ? QStringLiteral("Connected") : "Connected as " + status.account;
        QStringList lacking;
        for (const auto &scope : status.missing) lacking << permission(scope);
        const QString words = !lacking.isEmpty() ? who + ", but it may not read " + joined(lacking) + "."
            : !status.problem.isEmpty() ? status.problem : who + ", but it lacks a permission.";
        return {"warning", words, {"replace", "disconnect"}, {}};
    }
    case State::Unreachable: {
        QString words = status.problem.isEmpty() ? name + " cannot be reached." : status.problem;
        if (!words.endsWith('.')) words += '.';
        if (status.workedAt.isValid()) words += " Last worked " + shortTime(status.workedAt, now, zone) + ".";
        return {"warning", words, {"again", "edit", "disconnect"}, {}};
    }
    case State::Unchecked: break;
    }
    // Without a state Core cannot check, nor disconnect.
    if (!status.state) return {"empty", "Saved, not checked", {"edit"}, {}};
    Card c{"empty", "Saved, not checked yet", {"now", "edit", "disconnect"}, {}};
    // Core could not even try the login and says why, as when its token is for another server.
    if (!loginName(service).isEmpty() && !status.problem.isEmpty()) {
        c.shape = "warning";
        c.note = status.problem;
    }
    return c;
}

} // namespace

Card card(const QString &service, const Status &status, const QDateTime &now, const QTimeZone &zone)
{
    Card c = plainCard(service, status, now, zone);
    c.about = status.note;
    const QString login = loginName(service);
    if (login.isEmpty()) return c;
    if (in(service, "yumdrake_agents") && status.state == State::Connected) {
        if (status.access == QLatin1String("read_only")) c.words += QStringLiteral(", read-only");
        else if (status.access == QLatin1String("changes")) c.words += QStringLiteral(", may change things");
    }
    // The words go on after the login's name; a name of a service keeps its capital.
    for (const char *start : {"Connected", "Not ", "Saved"})
        if (c.words.startsWith(QLatin1String(start))) c.words[0] = c.words.at(0).toLower();
    c.words.prepend(login + ": ");
    return c;
}

QString actionTitle(const QString &action)
{
    if (action == QLatin1String("connect")) return QString::fromUtf8("Connect\u2026");
    if (action == QLatin1String("edit")) return QStringLiteral("Edit");
    if (action == QLatin1String("disconnect")) return QStringLiteral("Disconnect");
    if (action == QLatin1String("replace")) return QStringLiteral("Replace token");
    if (action == QLatin1String("again")) return QStringLiteral("Check again");
    return QStringLiteral("Check now");
}

QString cleanToken(const QString &pasted)
{
    QString kept;
    for (const char32_t c : pasted.toUcs4()) {
        const auto category = QChar::category(c);
        if (QChar::isSpace(c) || category == QChar::Other_Control || category == QChar::Other_Format || ignorable(c)) continue;
        kept += QString::fromUcs4(&c, 1);
    }
    return kept;
}

QString cleanSite(const QString &pasted)
{
    QString rest = cleanToken(pasted).toLower();
    if (const auto scheme = rest.indexOf("://"); scheme >= 0) rest = rest.mid(scheme + 3);
    qsizetype end = 0;
    while (end < rest.size() && !QStringLiteral("/?#\\").contains(rest.at(end))) ++end;
    rest.truncate(end);
    if (const auto at = rest.lastIndexOf('@'); at >= 0) rest = rest.mid(at + 1);
    const auto colon = rest.indexOf(':');
    QString host = colon < 0 ? rest : rest.left(colon);
    const QString port = colon < 0 ? QString() : rest.mid(colon + 1);
    while (host.endsWith('.')) host.chop(1);
    if (host.isEmpty()) return {};
    if (!host.contains('.')) host += ".atlassian.net";
    return port.isEmpty() ? host : host + ':' + port;
}

QString jqlOrDefault(const QString &jql) { return jql.trimmed().isEmpty() ? sy::Settings().jiraJql : jql; }

QString ticketCount(int count) { return QStringLiteral("Finds %1 %2").arg(count).arg(count == 1 ? "ticket" : "tickets"); }

QString withoutToken(QString message, const QString &token)
{
    return token.isEmpty() ? message : message.replace(token, QString::fromUtf8("\u2022\u2022\u2022"));
}

QString Problem::button() const { return "Open " + title(service) + " settings"; }

QString Problem::line() const
{
    const QString name = title(service);
    return words.startsWith(name + ' ') ? words : name + ": " + words;
}

QList<Problem> problems(const QList<Status> &statuses, const QStringList &enabledSources, const QDateTime &now, const QTimeZone &zone)
{
    QList<Problem> out;
    for (const QString &service : kSources) {
        if (!enabledSources.contains(service)) continue;
        for (const Status &status : statuses) {
            if (status.name != service || !status.state) continue;
            // Without view_logs the Inbox lists every run: the card says what is missing.
            if (service == QLatin1String("yumdrake") && *status.state == State::Incomplete && status.missing == QStringList{"view_logs"}) continue;
            const Card c = plainCard(service, status, now, zone);
            if (*status.state == State::Refused || *status.state == State::Incomplete) out << Problem{service, c.words};
            // Signed in, and something is still wrong: Jira does not accept the query.
            else if (*status.state == State::Connected && !c.note.isEmpty()) out << Problem{service, c.note};
        }
    }
    return out;
}

QJsonObject changes(const QJsonObject &draft, const QJsonObject &base)
{
    QJsonObject out;
    for (auto it = draft.begin(); it != draft.end(); ++it)
        if (base.value(it.key()) != it.value()) out.insert(it.key(), it.value());
    return out;
}

QJsonObject rebased(const QJsonObject &draft, const QJsonObject &old, const QJsonObject &newer)
{
    QJsonObject merged = newer;
    const QJsonObject edited = changes(draft, old);
    for (auto it = edited.begin(); it != edited.end(); ++it) merged.insert(it.key(), it.value());
    if (!edited.contains("enabled_sources")) return merged;
    const QJsonArray mine = draft.value("enabled_sources").toArray(), was = old.value("enabled_sources").toArray(),
                     now = newer.value("enabled_sources").toArray();
    QJsonArray sources = now;
    for (const QString &source : kSources) {
        const bool wanted = mine.contains(source);
        if (wanted == was.contains(source) || wanted == sources.contains(source)) continue;
        if (wanted) sources.append(source);
        else for (qsizetype i = sources.size(); i-- > 0;) if (sources.at(i).toString() == source) sources.removeAt(i);
    }
    merged.insert("enabled_sources", sources);
    return merged;
}

} // namespace sy::connectors
