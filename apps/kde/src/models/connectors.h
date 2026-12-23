// Connecting Jira, GitHub, Slack and 1Password: the words, buttons and rules, without any screen.
// docs/superpowers/specs/2026-12-23-connectors-design.md. The cases are those of the Mac app's ConnectorRulesTests.
#pragma once
#include <QDateTime>
#include <QJsonObject>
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
    static Status fromJson(const QJsonObject &o);
};

/// "jira", "github", "slack", "onepassword".
QStringList services();
QString title(const QString &service);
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
    /// "connect", "edit", "disconnect", "replace", "again", "now"
    QStringList actions;
    /// What is wrong although the login works.
    QString note;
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

} // namespace sy::connectors
