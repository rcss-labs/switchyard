// Connecting Jira, GitHub, Slack and 1Password: the words, buttons and rules, without any screen.
// docs/superpowers/specs/2026-12-23-connectors-design.md. The cases are those of the Mac app's ConnectorRulesTests.
#pragma once
#include <QDateTime>
#include <QJsonObject>
#include <QLocale>
#include <QStringList>
#include <QTimeZone>
#include <QUrl>
#include <optional>

namespace sy::connectors {

enum class State { NotSet, Connected, Refused, Incomplete, Unreachable, Unchecked };

/// One entry of `connectors.list`. An older Core sends only `name` and `is_set`: no state.
struct Status {
    QString name;
    bool configured = false;
    std::optional<State> state;
    QString account, place, problem;
    QStringList missing;
    QDateTime checkedAt, workedAt;
    /// What the token may do, "read_only" or "changes"; a sentence that is no problem; and whether the command
    /// `yumdrake` is missing here. Only the Yumdrake entries say them.
    QString access, note;
    bool cliMissing = false;
    /// What the owner can run, as Core sends it for an expired AWS login.
    QString command;
    static Status fromJson(const QJsonObject &o);
};

/// "jira", "github", "slack", "onepassword", Yumdrake's two logins "yumdrake" and "yumdrake_agents", and "aws".
QStringList services();
QString title(const QString &service);
/// "Inbox" or "Agents" for Yumdrake's two logins, which share a card; empty for the others.
QString loginName(const QString &service);
/// `scheme://host[:port]` of what was pasted or typed; empty when it is no address Switchyard sends a token to.
QString yumdrakeServer(const QString &pasted);
QString yumdrakeReleases();
/// Whether it feeds an Inbox source; 1Password feeds none.
bool isSource(const QString &service);
/// What the form asks for, in this order: "site", "email", "token".
QStringList fields(const QString &service);
/// The field an error of Core belongs to. One that this form does not have is about the token.
QString fieldOf(const QString &service, const QString &sent);
QUrl tokenPage(const QString &service);
QString tokenPageTitle(const QString &service);
QString permissions(const QString &service);

struct Card {
    /// "empty", "filled" or "warning": told apart by shape as well as by colour.
    QString shape, words;
    /// "connect", "edit", "disconnect", "replace", "again", "now"; AWS has "cancel" while it connects
    QStringList actions;
    /// What is wrong although the login works.
    QString note;
    /// What Core says beside the state that is no problem.
    QString about;
};
Card card(const QString &service, const Status &status, const QDateTime &now, const QTimeZone &zone);
QString actionTitle(const QString &action);

/// A token or e-mail address holds no white space and nothing invisible, so a paste loses them.
QString cleanToken(const QString &pasted);
/// The host of what was pasted or typed; a word without a dot is a team of atlassian.net.
QString cleanSite(const QString &pasted);
/// An emptied query is the default one again.
QString jqlOrDefault(const QString &jql);
QString ticketCount(int count);
/// Core never repeats a token; this keeps it that way on screen if it ever did.
QString withoutToken(QString message, const QString &token);

/// A source that is on and needs the owner: a row at the top of the Inbox.
struct Problem {
    QString service, words;
    QString button() const;
    /// The words of most states begin with the service; the others are prefixed with it.
    QString line() const;
};
QList<Problem> problems(const QList<Status> &statuses, const QStringList &enabledSources, const QDateTime &now, const QTimeZone &zone);

/// The keys whose values differ from `base`, as `settings.save` takes them: Core keeps every key it is not sent.
QJsonObject changes(const QJsonObject &draft, const QJsonObject &base);
/// `draft`, made from `old`, moved onto `newer`: what the owner edited stays, the rest is what is stored now.
/// Each source of `enabled_sources` counts on its own.
QJsonObject rebased(const QJsonObject &draft, const QJsonObject &old, const QJsonObject &newer);

// ---- AWS (docs/api.md "AWS") -------------------------------------------------------------------------

/// One SSO profile of `aws.profiles`.
struct AwsProfile {
    QString name, accountId, sameAs, problem, command;
    bool on = false;
};
struct AwsProfiles {
    bool loaded = false;
    QList<AwsProfile> list;
    QStringList regions;
    int roundSeconds = 0;
    std::optional<double> costPerMonth;
    QDateTime nextCostCheck;
    static AwsProfiles fromJson(const QJsonObject &o);
};

/// `Settings.aws` as stored, with the defaults for what is not there. It is saved whole, so nothing is left out.
QJsonObject awsSetting(const QJsonObject &stored);
/// `draft` with one profile switched. `stored` is what Core has: a switch that is put back leaves nothing to save.
QJsonObject awsWithProfile(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &name, bool on);
/// `draft` with one profile asked about costs or not. The last one stays: an empty list means all of them.
QJsonObject awsWithCostProfile(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &name, bool on);
/// The regions field: what is stored, else the regions Core says are in use.
QString awsRegionsText(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles);
QJsonObject awsWithRegions(const QJsonObject &draft, const QJsonObject &stored, const AwsProfiles &profiles, const QString &text);
/// An amount in US dollars as the owner writes it; none when it is no amount of 0 or more. Digits are never grouped,
/// so that "2,5" is not read as 25, and a separator before exactly three digits, which could mean either, is refused.
std::optional<double> awsAmount(const QString &text, const QLocale &locale);
/// With the locale's decimal separator, so that it reads back.
QString awsAmountText(double amount, const QLocale &locale);

/// A profile of the card.
struct AwsRow {
    QString name, account;
    bool on = false;
    QString problem, command, sameAs; ///< `command` renews its login; `sameAs` is "Same account as NAME"
};
/// A switch is Core's answer, except where the owner changed it in `draft` and `stored` does not say so yet. A command
/// that renews a login is said once.
QList<AwsRow> awsRows(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored);
/// Whether costs are on and none of the profiles chosen for them is.
bool awsCostsIdle(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored);
/// A profile that can be asked about costs: those that are on.
struct AwsCostRow {
    QString name;
    bool checked = false, last = false;
};
QList<AwsCostRow> awsCostRows(const AwsProfiles &profiles, const QJsonObject &draft, const QJsonObject &stored);
QString awsRoundSentence(int roundSeconds);
/// What the cost checks cost and, while they are on, when the next is. Both numbers are Core's.
QString awsCostSentence(const AwsProfiles &profiles, bool costsOn, const QDateTime &now, const QTimeZone &zone);
/// The commands that renew the expired logins, each once. `status` is the connector's entry, if there is one.
QStringList awsCommands(const AwsProfiles &profiles, const Status *status);
QString awsLoginLine(const QString &command);

} // namespace sy::connectors
