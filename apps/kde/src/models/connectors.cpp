#include "connectors.h"

#include <QHostAddress>
#include <QJsonArray>
#include <QRegularExpression>
#include <QSet>
#include <cmath>

#include "client/wire.h"

namespace sy::connectors {

namespace {
bool in(const QString &service, const char *name) { return service == QLatin1String(name); }
const QStringList kSources{"jira", "github", "slack", "yumdrake", "aws"};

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
    s.command = o.value("command").toString();
    return s;
}

QStringList services() { return {"jira", "github", "slack", "onepassword", "yumdrake", "yumdrake_agents", "aws"}; }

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
    if (in(service, "aws")) return QStringLiteral("AWS");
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
    // AWS has no token to replace: it is asked again, or disconnected.
    if (in(service, "aws")) {
        const QStringList connected{"now", "disconnect"}, failed{"again", "disconnect"};
        if (state == State::Connected) return {"filled", "Connected", connected, {}};
        if (state == State::Unchecked) return {"empty", "Connected, not checked yet", connected, {}};
        if (state == State::Refused) return {"warning", status.problem.isEmpty() ? QStringLiteral("AWS refuses every login.") : status.problem, failed, {}};
        if (state != State::NotSet) {
            QString words = status.problem.isEmpty() ? name + " cannot be reached." : status.problem;
            if (!words.endsWith('.')) words += '.';
            return {"warning", words, failed, {}};
        }
    }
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
    if (action == QLatin1String("cancel")) return QStringLiteral("Cancel");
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
            // An expired AWS login has a row of its own, with the command.
            if (service == QLatin1String("aws") && !status.command.isEmpty()) continue;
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

namespace {
QString nameOf(const QJsonValue &choice) { return choice.toObject().value("name").toString(); }
qsizetype indexOf(const QJsonArray &choices, const QString &name)
{
    for (qsizetype i = 0; i < choices.size(); ++i)
        if (nameOf(choices.at(i)) == name) return i;
    return -1;
}
QStringList strings(const QJsonValue &list)
{
    QStringList out;
    for (const auto &x : list.toArray()) out << x.toString();
    return out;
}

QJsonObject awsRebased(const QJsonObject &draft, const QJsonObject &old, const QJsonObject &newer)
{
    QJsonObject merged = newer;
    const QJsonObject edited = changes(draft, old);
    for (auto it = edited.begin(); it != edited.end(); ++it)
        if (it.key() != QLatin1String("profiles")) merged.insert(it.key(), it.value());
    if (!edited.contains("profiles")) return merged;
    const QJsonArray mine = draft.value("profiles").toArray(), was = old.value("profiles").toArray();
    QJsonArray profiles = newer.value("profiles").toArray();
    for (const auto &choice : mine) {
        const qsizetype before = indexOf(was, nameOf(choice)), at = indexOf(profiles, nameOf(choice));
        if (before >= 0 && was.at(before) == choice) continue;
        if (at >= 0) profiles.replace(at, choice);
        else profiles.append(choice);
    }
    for (const auto &choice : was)
        if (indexOf(mine, nameOf(choice)) < 0)
            if (const qsizetype at = indexOf(profiles, nameOf(choice)); at >= 0) profiles.removeAt(at);
    merged.insert("profiles", profiles);
    return merged;
}

QJsonValue choiceFor(const QJsonObject &setting, const QString &name)
{
    const QJsonArray choices = setting.value("profiles").toArray();
    const qsizetype at = indexOf(choices, name);
    return at < 0 ? QJsonValue(QJsonValue::Undefined) : choices.at(at);
}
/// Core's answer, except for what the owner changed and has not saved.
bool switchedOn(const AwsProfile &profile, const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored)
{
    const QJsonValue mine = choiceFor(draft, profile.name);
    if (mine != choiceFor(stored, profile.name)) return mine.isUndefined() ? profile.on : mine.toObject().value("on").toBool();
    // A choice that was stored before counts again once the owner switched off the other of its account.
    if (mine.toObject().value("on").toBool())
        for (const AwsProfile &other : profiles.list) {
            const QJsonValue theirs = choiceFor(draft, other.name);
            if (other.name != profile.name && other.accountId == profile.accountId && theirs != choiceFor(stored, other.name)
                && !theirs.isUndefined() && !theirs.toObject().value("on").toBool())
                return true;
        }
    return profile.on;
}
QStringList namesOn(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored)
{
    QStringList out;
    for (const AwsProfile &p : profiles.list)
        if (switchedOn(p, profiles, draft, stored)) out << p.name;
    return out;
}
void choose(QJsonObject &draft, const QJsonObject &stored, const AwsProfile &profile, bool on)
{
    QJsonArray choices = draft.value("profiles").toArray();
    const qsizetype at = indexOf(choices, profile.name);
    // What Core does anyway, and was never chosen: nothing to say about it.
    if (indexOf(stored.value("profiles").toArray(), profile.name) < 0 && on == profile.on) {
        if (at >= 0) choices.removeAt(at);
    } else {
        QJsonObject choice = at >= 0 ? choices.at(at).toObject() : QJsonObject{{"name", profile.name}};
        choice.insert("on", on);
        if (at >= 0) choices.replace(at, choice);
        else choices.append(choice);
    }
    draft.insert("profiles", choices);
}
} // namespace

AwsProfiles AwsProfiles::fromJson(const QJsonObject &o)
{
    AwsProfiles out;
    out.loaded = true;
    for (const auto &x : o.value("profiles").toArray()) {
        const QJsonObject p = x.toObject();
        out.list << AwsProfile{p.value("name").toString(), p.value("account_id").toString(), p.value("same_as").toString(),
                               p.value("problem").toString(), p.value("command").toString(), p.value("on").toBool()};
    }
    out.regions = strings(o.value("regions"));
    out.roundSeconds = o.value("round_seconds").toInt();
    if (o.value("cost_per_month_usd").isDouble()) out.costPerMonth = o.value("cost_per_month_usd").toDouble();
    out.nextCostCheck = QDateTime::fromString(o.value("next_cost_check").toString(), Qt::ISODateWithMs);
    return out;
}

QJsonObject awsSetting(const QJsonObject &stored)
{
    QJsonObject out{{"regions", QJsonArray()}, {"alarms", true}, {"tag_key", ""}, {"tag_value", ""}, {"costs", true},
                    {"cost_profiles", QJsonArray()}, {"cost_min_usd", 5.0}, {"profiles", QJsonArray()}};
    for (auto it = stored.begin(); it != stored.end(); ++it) out.insert(it.key(), it.value());
    return out;
}

QJsonObject awsWithProfile(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &name, bool on)
{
    QJsonObject out = draft;
    for (const AwsProfile &chosen : profiles.list) {
        if (chosen.name != name) continue;
        choose(out, stored, chosen, on);
        if (!on) continue;
        // One profile of an account is asked, so that nothing is asked twice. It takes the other's place for costs too.
        QStringList costs = strings(out.value("cost_profiles"));
        for (const AwsProfile &other : profiles.list) {
            if (other.name == name || other.accountId != chosen.accountId) continue;
            if (switchedOn(other, profiles, out, stored)) choose(out, stored, other, false);
            costs.replaceInStrings(QRegularExpression(QRegularExpression::anchoredPattern(QRegularExpression::escape(other.name))), name);
        }
        costs.removeDuplicates();
        if (costs != strings(out.value("cost_profiles"))) out.insert("cost_profiles", QJsonArray::fromStringList(costs));
    }
    return out;
}

QJsonObject awsWithCostProfile(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &name, bool on)
{
    const QStringList asked = namesOn(profiles, draft, stored);
    QStringList list = strings(draft.value("cost_profiles"));
    if (list.isEmpty()) list = asked;
    if (on) {
        if (!list.contains(name)) list << name;
    } else {
        if (std::count_if(asked.begin(), asked.end(), [&](const QString &n) { return list.contains(n); }) < 2) return draft;
        list.removeAll(name);
    }
    QJsonObject out = draft;
    const QStringList before = strings(stored.value("cost_profiles"));
    const bool all = std::all_of(asked.begin(), asked.end(), [&](const QString &n) { return list.contains(n); });
    if (QSet<QString>(list.begin(), list.end()) == QSet<QString>(before.begin(), before.end()))
        out.insert("cost_profiles", stored.value("cost_profiles").toArray());
    else if (all && list.size() == asked.size())
        out.insert("cost_profiles", QJsonArray());
    else
        out.insert("cost_profiles", QJsonArray::fromStringList(list));
    return out;
}

QString awsRegionsText(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles)
{
    const QStringList set = strings(draft.value("regions"));
    if (!set.isEmpty()) return set.join(QStringLiteral(", "));
    // Emptied, and not yet saved: the field stays empty.
    return strings(stored.value("regions")).isEmpty() ? profiles.regions.join(QStringLiteral(", ")) : QString();
}

QJsonObject awsWithRegions(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &text)
{
    static const QRegularExpression between(QStringLiteral("[,;\\s]+"));
    QStringList regions = text.split(between, Qt::SkipEmptyParts);
    regions.removeDuplicates();
    // The regions of the profiles, shown while none are set, are not thereby set.
    if (strings(stored.value("regions")).isEmpty() && regions == profiles.regions) regions.clear();
    QJsonObject out = draft;
    out.insert("regions", QJsonArray::fromStringList(regions));
    return out;
}

std::optional<double> awsAmount(const QString &text, const QLocale &locale)
{
    QString typed = text.trimmed();
    if (typed.startsWith('$')) typed = typed.mid(1).trimmed();
    // "1.000" or "1,000" is one or a thousand, by who writes it.
    static const QRegularExpression either(QStringLiteral("^\\d*[.,]\\d{3}$"));
    if (either.match(typed).hasMatch()) return std::nullopt;
    typed.replace(locale.decimalPoint(), QStringLiteral("."));
    static const QRegularExpression number(QStringLiteral("^(\\d+(\\.\\d*)?|\\.\\d+)$"));
    if (!number.match(typed).hasMatch()) return std::nullopt;
    bool ok = false;
    const double amount = typed.toDouble(&ok);
    return ok && std::isfinite(amount) ? std::optional<double>(amount) : std::nullopt;
}

QString awsAmountText(double amount, const QLocale &locale)
{
    return QLocale::c().toString(amount, 'f', QLocale::FloatingPointShortest).replace(QLatin1String("."), locale.decimalPoint());
}

QList<AwsRow> awsRows(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored)
{
    const QStringList on = namesOn(profiles, draft, stored);
    QStringList said;
    QList<AwsRow> out;
    for (const AwsProfile &p : profiles.list) {
        const QString account = p.accountId.size() > 8 ? p.accountId.left(4) + QChar(0x2026) + p.accountId.right(4) : p.accountId;
        AwsRow row{p.name, account, on.contains(p.name), p.problem, {}, {}};
        if (!p.problem.isEmpty() && !p.command.isEmpty() && !said.contains(p.command)) {
            row.command = p.command;
            said << p.command;
        }
        if (!row.on && on.contains(p.sameAs)) row.sameAs = "Same account as " + p.sameAs;
        out << row;
    }
    return out;
}

QList<AwsCostRow> awsCostRows(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored)
{
    const QStringList list = strings(draft.value("cost_profiles"));
    QList<AwsCostRow> out;
    for (const QString &name : namesOn(profiles, draft, stored)) out << AwsCostRow{name, list.isEmpty() || list.contains(name), false};
    if (std::count_if(out.begin(), out.end(), [](const AwsCostRow &r) { return r.checked; }) == 1)
        for (AwsCostRow &row : out) row.last = row.checked;
    return out;
}

bool awsCostsIdle(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored)
{
    if (!draft.value("costs").toBool(true) || profiles.list.isEmpty()) return false;
    const QList<AwsCostRow> rows = awsCostRows(profiles, draft, stored);
    return std::none_of(rows.begin(), rows.end(), [](const AwsCostRow &r) { return r.checked; });
}

QString awsRoundSentence(int roundSeconds)
{
    if (roundSeconds <= 0) return {};
    const int minutes = qMax(1, (roundSeconds + 30) / 60);
    return QStringLiteral("Checked about every %1 %2").arg(minutes).arg(minutes == 1 ? "minute" : "minutes");
}

QString awsCostSentence(const AwsProfiles &profiles, bool costsOn, const QDateTime &now, const QTimeZone &zone)
{
    if (!profiles.costPerMonth) return {};
    QString words = "Once a day: about $" + QString::number(*profiles.costPerMonth, 'f', 2) + " a month.";
    if (!costsOn || !profiles.nextCostCheck.isValid()) return words;
    const QDateTime next = profiles.nextCostCheck.toTimeZone(zone);
    const qint64 days = now.toTimeZone(zone).date().daysTo(next.date());
    const QString day = days <= 0 ? QStringLiteral("today") : days == 1 ? QStringLiteral("tomorrow") : QLocale::c().toString(next.date(), QStringLiteral("d MMM"));
    return words + " Next: " + day + ", " + QLocale::c().toString(next.time(), QStringLiteral("HH:mm"));
}

QStringList awsCommands(const AwsProfiles &profiles, const Status *status)
{
    QStringList out;
    for (const AwsProfile &p : profiles.list)
        if (p.on && !p.command.isEmpty()) out << p.command;
    if (status && status->state == State::Refused && !status->command.isEmpty()) out << status->command;
    out.removeDuplicates();
    return out;
}

QString awsLoginLine(const QString &command) { return "Your AWS login has expired. Run " + command; }

QJsonObject rebased(const QJsonObject &draft, const QJsonObject &old, const QJsonObject &newer)
{
    QJsonObject merged = newer;
    const QJsonObject edited = changes(draft, old);
    for (auto it = edited.begin(); it != edited.end(); ++it) merged.insert(it.key(), it.value());
    // `aws` is saved whole: each of its fields, and each profile's choice, counts on its own.
    if (edited.contains("aws") && newer.value("aws").isObject())
        merged.insert("aws", awsRebased(draft.value("aws").toObject(), old.value("aws").toObject(), newer.value("aws").toObject()));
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
