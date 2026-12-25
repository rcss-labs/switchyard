// The connector cards, the one form of all services, the JQL test and the Inbox rows, as plain properties for QML.
// The words and rules are in connectors.h. docs/superpowers/specs/2026-12-23-connectors-design.md.
#pragma once
#include <QJsonObject>
#include <QSet>
#include <QVariantList>
#include <memory>

#include "connectors.h"
#include "insightcontrollers.h"

namespace sy {

class OneShotCall;

class ConnectorsController : public QObject {
    Q_OBJECT
    /// False when Core has no connectors.* at all.
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// False for a Core from before Yumdrake: it is then named nowhere.
    Q_PROPERTY(bool yumdrake READ offersYumdrake NOTIFY changed)
    /// A Core with `aws_inbox`; without it AWS is named nowhere and nothing of it is asked.
    Q_PROPERTY(bool aws READ awsSupported NOTIFY changed)
    /// Whether AWS is a source of the Inbox now; `awsGone` once the settings are read and it is not.
    Q_PROPERTY(bool awsSource READ awsSource NOTIFY changed)
    Q_PROPERTY(bool awsGone READ awsGone NOTIFY changed)
    /// {loaded, none, error, interval, schedule}: what Core last said about the AWS profiles.
    Q_PROPERTY(QVariantMap awsState READ awsState NOTIFY changed)
    /// [{command, line}]: one row above the Inbox for each command that renews an expired login.
    Q_PROPERTY(QVariantList awsLogins READ awsLogins NOTIFY changed)
    /// Why connecting AWS failed, and the command that would help.
    Q_PROPERTY(QString awsFailure READ awsFailure NOTIFY changed)
    Q_PROPERTY(QString awsFailureCommand READ awsFailureCommand NOTIFY changed)
    /// {service: {title, named, loaded, shape, words, note, about, cliMissing, configured, checking, actions: [{id, title, name}]}}
    Q_PROPERTY(QVariantMap cards READ cards NOTIFY changed)
    /// [{service, line, button}]
    Q_PROPERTY(QVariantList problems READ problems NOTIFY changed)
    /// Whether Jira's query can be tested: a Core that knows states, and a saved token.
    Q_PROPERTY(bool testable READ testable NOTIFY changed)
    /// The card the owner was sent to from the Inbox or a notification.
    Q_PROPERTY(QString focused READ focused NOTIFY focusedChanged)

    // The form: "" is closed.
    Q_PROPERTY(QString formService READ formService NOTIFY formChanged)
    Q_PROPERTY(QString formTitle READ formTitle NOTIFY formChanged)
    Q_PROPERTY(QStringList formFields READ formFields NOTIFY formChanged)
    Q_PROPERTY(QString submitTitle READ submitTitle NOTIFY formChanged)
    Q_PROPERTY(QString tokenHint READ tokenHint NOTIFY formChanged)
    Q_PROPERTY(QString tokenPageTitle READ tokenPageTitle NOTIFY formChanged)
    Q_PROPERTY(QString permissions READ permissions NOTIFY formChanged)
    Q_PROPERTY(QString site READ site WRITE setSite NOTIFY formChanged)
    Q_PROPERTY(QString email READ email WRITE setEmail NOTIFY formChanged)
    Q_PROPERTY(QString token READ token WRITE setToken NOTIFY formChanged)
    Q_PROPERTY(bool checking READ checking NOTIFY formChanged)
    // Yumdrake's form has a second token, for agents, and offers its token page only for a valid server.
    Q_PROPERTY(QString agentsToken READ agentsToken WRITE setAgentsToken NOTIFY formChanged)
    Q_PROPERTY(QString agentsTokenHint READ agentsTokenHint NOTIFY formChanged)
    Q_PROPERTY(QString agentsPermissions READ agentsPermissions CONSTANT)
    Q_PROPERTY(bool tokenPageOffered READ tokenPageOffered NOTIFY formChanged)
    Q_PROPERTY(QString releases READ releases CONSTANT)
    Q_PROPERTY(QString failedField READ failedField NOTIFY formChanged)
    Q_PROPERTY(QString failure READ failure NOTIFY formChanged)
    Q_PROPERTY(bool offersUnchecked READ offersUnchecked NOTIFY formChanged)
    Q_PROPERTY(bool canSubmit READ canSubmit NOTIFY formChanged)

    Q_PROPERTY(bool testing READ testing NOTIFY queryChanged)
    Q_PROPERTY(QString testCount READ testCount NOTIFY queryChanged)
    Q_PROPERTY(QString testError READ testError NOTIFY queryChanged)

public:
    /// `socketPath` is where connectors.connect opens a connection of its own.
    ConnectorsController(RpcFunction rpc, std::function<QString()> socketPath, QObject *parent = nullptr);
    ~ConnectorsController() override;

    bool supported() const { return m_supported; }
    bool offersYumdrake() const { return status(QStringLiteral("yumdrake")) != nullptr; }
    QVariantMap cards() const;
    QVariantList problems() const;
    bool testable() const;
    QString focused() const { return m_focused; }
    bool awsSupported() const { return m_awsSupported; }
    QJsonObject settings() const { return m_settings; }
    /// The settings were saved, `before` being the `aws` they had: the changed choices show until Core answers anew.
    void awsSaved(const QJsonObject &before);
    bool awsSource() const;
    bool awsGone() const { return !m_settings.isEmpty() && !awsSource(); }
    void setAwsSupported(bool supported);
    QVariantMap awsState() const;
    QVariantList awsLogins() const;
    bool awsConnecting() const { return m_awsSending != nullptr; }
    QString awsFailure() const { return m_awsFailure; }
    QString awsFailureCommand() const { return m_awsCommand; }
    /// Reads `aws.profiles` again; nothing without the capability.
    Q_INVOKABLE void refreshAws();
    Q_INVOKABLE void cancelAws();
    Q_INVOKABLE void copyCommand(const QString &command) { emit copyRequested(command); }
    /// The card's draft of `Settings.aws` (connectors.h).
    Q_INVOKABLE QVariantMap awsSetting(const QVariantMap &stored) const;
    /// {profiles: [{name, account, on, lines, problem, command}], costs: [{name, checked, last}], costsIdle, commands, regions, tagMissing}
    Q_INVOKABLE QVariantMap awsView(const QVariantMap &draft, const QVariantMap &stored) const;
    /// `draft` with one field set.
    Q_INVOKABLE QVariantMap awsWith(const QVariantMap &draft, const QString &key, const QVariant &value) const;
    Q_INVOKABLE QVariantMap awsWithProfile(const QVariantMap &draft, const QVariantMap &stored, const QString &name, bool on) const;
    Q_INVOKABLE QVariantMap awsWithCostProfile(const QVariantMap &draft, const QVariantMap &stored, const QString &name, bool on) const;
    Q_INVOKABLE QVariantMap awsWithRegions(const QVariantMap &draft, const QVariantMap &stored, const QString &text) const;
    /// Undefined when the text is no amount.
    Q_INVOKABLE QVariant awsAmount(const QString &text) const;
    Q_INVOKABLE QString awsAmountText(double amount) const { return connectors::awsAmountText(amount, QLocale()); }
    /// Whether two drafts would be stored as the same.
    Q_INVOKABLE bool awsSame(const QVariantMap &a, const QVariantMap &b) const { return QJsonObject::fromVariantMap(a) == QJsonObject::fromVariantMap(b); }
    const connectors::Status *status(const QString &service) const;

    QString formService() const { return m_form.service; }
    QString formTitle() const;
    QStringList formFields() const;
    QString submitTitle() const;
    QString tokenHint() const;
    QString tokenPageTitle() const;
    QString permissions() const;
    QString site() const { return m_form.site; }
    QString email() const { return m_form.email; }
    QString token() const { return m_form.token; }
    void setSite(const QString &text);
    void setEmail(const QString &text);
    void setToken(const QString &text);
    bool checking() const { return m_checking; }
    QString agentsToken() const { return m_form.agentsToken; }
    void setAgentsToken(const QString &text);
    QString agentsTokenHint() const;
    QString agentsPermissions() const { return connectors::permissions(QStringLiteral("yumdrake_agents")); }
    bool tokenPageOffered() const;
    QString releases() const { return connectors::yumdrakeReleases(); }
    QString failedField() const { return m_failedField; }
    QString failure() const { return m_failure; }
    bool offersUnchecked() const;
    bool canSubmit() const;

    bool testing() const { return m_testing; }
    QString testCount() const { return m_testCount; }
    QString testError() const { return m_testError; }

    /// The stored settings: what the Jira form starts with, and which sources are on.
    void setSettings(const QJsonObject &settings);
    void setCheckTimeout(int ms) { m_timeout = ms; }

    Q_INVOKABLE void refresh();
    Q_INVOKABLE void open(const QString &service);
    /// Cancel: a running check ends with its connection and saves nothing; everything typed is wiped.
    Q_INVOKABLE void close();
    Q_INVOKABLE void submit(bool unchecked = false);
    /// The Site field was left: what was typed becomes a host name.
    Q_INVOKABLE void leaveSite();
    /// The field that gets the keyboard when the form opens.
    Q_INVOKABLE QString firstEmptyField() const;
    Q_INVOKABLE void openTokenPage();
    Q_INVOKABLE void check(const QString &service);
    Q_INVOKABLE void disconnectService(const QString &service);
    Q_INVOKABLE QString disconnectMessage(const QString &service) const;
    Q_INVOKABLE void testQuery(const QString &jql);
    Q_INVOKABLE void queryEdited();
    Q_INVOKABLE QString jqlOrDefault(const QString &jql) const { return connectors::jqlOrDefault(jql); }
    Q_INVOKABLE void focus(const QString &service);
    /// The service a connector_refused notice is about: its `connector`, else the one its title names.
    QString noticeService(const QString &connector, const QString &title) const;

signals:
    void changed();
    void focusedChanged();
    void formChanged();
    /// Core refused `field`: it gets the keyboard, its text selected.
    void refused(const QString &field);
    void queryChanged();
    /// Core changed settings (a connect, a disconnect): read them again.
    void settingsStale();
    void loadFailed(const QString &message); // empty: the list loaded
    void failed(const QString &message);
    /// `yumdrakeServer`: the server of the form, which may be a plain-http one on this computer.
    void openLink(const QString &url, const QString &yumdrakeServer = QString());
    void copyRequested(const QString &text);

private:
    struct Form {
        QString service, mode, site, email, token;
        bool savedToken = false, checks = true;
        // Yumdrake: the second token, the login the form was opened from, the logins already saved with what is typed, and
        // for each saved login the server its token is for.
        QString agentsToken, opened;
        QStringList done;
        QMap<QString, QString> tokenAt;
    };
    /// What a failed Connect of AWS said goes once its entry says connected.
    void forgetAwsFailure();
    void apply(const QJsonObject &entry);
    void finished(const RpcResult &result);
    void connectOnOlderCore(const QJsonObject &params, const RpcResult &missing);
    bool keepsSavedToken() const { return m_form.mode == QLatin1String("edit") && m_form.savedToken; }
    void edited();
    /// Whether the saved token of this login is for another server than the one in the form: it has to be typed again.
    bool moved(const QString &login) const;
    QString yumdrakeHint(const QString &login) const;
    /// Whether a token is typed for this login that Core has not taken yet.
    bool typed(const QString &login) const;
    void submitYumdrake(bool unchecked);
    void finishYumdrake();
    void sendLogins(QStringList logins, const QString &server, bool unchecked);

    RpcFunction m_rpc;
    std::function<QString()> m_socketPath;
    QList<connectors::Status> m_statuses;
    bool m_supported = true;
    QSet<QString> m_checkingCards;
    QString m_focused;
    QJsonObject m_settings;
    /// Numbers the questions and answers about the list: an older answer does not overwrite a newer one.
    quint64 m_asked = 0, m_at = 0;

    Form m_form;
    quint64 m_formNumber = 0; // one opening of the form
    bool m_checking = false;
    QString m_failedField, m_failure;
    bool m_unreachable = false;
    std::unique_ptr<OneShotCall> m_sending;
    int m_timeout = 30000;

    void connectAws();

    bool m_awsSupported = false;
    connectors::AwsProfiles m_aws;
    QString m_awsError, m_awsFailure, m_awsCommand;
    /// As for the list: an older answer about the profiles does not overwrite a newer one.
    quint64 m_awsAsked = 0, m_awsAt = 0;
    std::unique_ptr<OneShotCall> m_awsSending;

    quint64 m_testNumber = 0;
    bool m_testing = false;
    QString m_testCount, m_testError;
};

} // namespace sy
