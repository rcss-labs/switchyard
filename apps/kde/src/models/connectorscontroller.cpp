#include "connectorscontroller.h"

#include <QJsonArray>

#include "client/oneshotcall.h"

namespace sy {

using connectors::State;
using connectors::Status;

namespace {
QString str(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).toString(); }
/// Overwrites the characters before they are let go.
void wipe(QString &secret)
{
    secret.fill(QChar(0));
    secret.clear();
}
QStringList sourcesOf(const QJsonObject &settings)
{
    QStringList out;
    for (const auto &v : settings.value("enabled_sources").toArray()) out << v.toString();
    return out;
}
}

ConnectorsController::ConnectorsController(RpcFunction rpc, std::function<QString()> socketPath, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_socketPath(std::move(socketPath)) {}

ConnectorsController::~ConnectorsController()
{
    wipe(m_form.token);
    wipe(m_form.agentsToken);
}

const Status *ConnectorsController::status(const QString &service) const
{
    for (const Status &s : m_statuses) if (s.name == service) return &s;
    return nullptr;
}

QVariantMap ConnectorsController::cards() const
{
    QVariantMap out;
    const QDateTime now = QDateTime::currentDateTimeUtc();
    for (const QString &service : connectors::services()) {
        // Two logins share a title: what names a button says which one is meant.
        const QString login = connectors::loginName(service);
        const QString named = connectors::title(service) + (login.isEmpty() ? QString() : " (" + login + ")");
        QVariantMap card{{"title", connectors::title(service)}, {"named", named}, {"loaded", false}, {"actions", QVariantList()}, {"checking", m_checkingCards.contains(service)}};
        if (const Status *s = status(service)) {
            const auto c = connectors::card(service, *s, now, QTimeZone::systemTimeZone());
            QVariantList actions;
            for (const QString &a : c.actions) {
                const QString label = connectors::actionTitle(a);
                const QString name = a == QLatin1String("again") || a == QLatin1String("now") ? label + ": " + named
                                                                                              : label + " " + named;
                actions << QVariantMap{{"id", a}, {"title", label}, {"name", name}};
            }
            if (service == QLatin1String("aws")) {
                actions.clear();
                for (const QString &a : awsConnecting() ? QStringList{"cancel"} : c.actions) {
                    // Without a profile there is nothing to connect.
                    if (a == QLatin1String("connect") && m_aws.loaded && m_aws.list.isEmpty()) continue;
                    const QString label = a == QLatin1String("connect") ? QStringLiteral("Connect") : connectors::actionTitle(a);
                    actions << QVariantMap{{"id", a}, {"title", label}, {"name", a == QLatin1String("again") || a == QLatin1String("now") ? label + ": AWS" : label + " AWS"}};
                }
            }
            card.insert("loaded", true);
            card.insert("shape", c.shape);
            card.insert("words", service == QLatin1String("aws") && awsConnecting() ? QStringLiteral("Checking your profiles...") : c.words);
            card.insert("note", c.note);
            card.insert("about", c.about);
            card.insert("cliMissing", s->cliMissing);
            card.insert("configured", s->configured);
            card.insert("actions", actions);
        }
        out.insert(service, card);
    }
    return out;
}

QVariantList ConnectorsController::problems() const
{
    QVariantList out;
    for (const auto &p : connectors::problems(m_statuses, sourcesOf(m_settings), QDateTime::currentDateTimeUtc(), QTimeZone::systemTimeZone()))
        out << QVariantMap{{"service", p.service}, {"line", p.line()}, {"button", p.button()}};
    return out;
}

bool ConnectorsController::testable() const
{
    const Status *jira = status(QStringLiteral("jira"));
    return jira && jira->state && jira->configured;
}

void ConnectorsController::setSettings(const QJsonObject &settings)
{
    m_settings = settings;
    emit changed();
}

void ConnectorsController::refresh()
{
    const quint64 mine = ++m_asked;
    m_rpc(QLatin1String(method::ConnectorsList), {}, [this, mine](const RpcResult &r) {
        if (!r.ok) {
            // An older Core does not have connectors.*: not an error.
            if (r.errorCode == error_code::MethodNotFound) {
                m_supported = false;
                m_statuses.clear();
                emit loadFailed({});
                emit changed();
            } else if (r.errorCode != error_code::Disconnected) {
                emit loadFailed(r.errorMessage);
            }
            return;
        }
        if (mine <= m_at) return;
        m_at = mine;
        m_supported = true;
        m_statuses.clear();
        for (const auto &x : r.result.toArray()) m_statuses << Status::fromJson(x.toObject());
        forgetAwsFailure();
        emit loadFailed({});
        emit changed();
        // A login that expires or works again changes the profiles with it.
        refreshAws();
    });
}

void ConnectorsController::forgetAwsFailure()
{
    const Status *entry = status(QStringLiteral("aws"));
    if (!entry || entry->state != connectors::State::Connected) return;
    m_awsFailure.clear();
    m_awsCommand.clear();
}

void ConnectorsController::apply(const QJsonObject &entry)
{
    const Status status = Status::fromJson(entry);
    if (status.name.isEmpty()) return;
    m_at = ++m_asked;
    bool found = false;
    for (Status &s : m_statuses)
        if (s.name == status.name) { s = status; found = true; }
    if (!found) m_statuses << status;
    forgetAwsFailure();
    emit changed();
}

// ---- the form ------------------------------------------------------------------------------------------

QString ConnectorsController::formTitle() const
{
    const QString name = connectors::title(m_form.service);
    if (m_form.mode == QLatin1String("connect")) return "Connect " + name;
    if (m_form.mode == QLatin1String("edit")) return "Edit " + name;
    return "Replace the " + name + " token";
}
QStringList ConnectorsController::formFields() const { return m_form.service.isEmpty() ? QStringList() : connectors::fields(m_form.service); }
QString ConnectorsController::submitTitle() const { return m_form.checks ? QStringLiteral("Check and save") : QStringLiteral("Save"); }
bool ConnectorsController::moved(const QString &login) const
{
    if (!m_form.tokenAt.contains(login)) return false;
    const QString at = m_form.tokenAt.value(login);
    return at.isEmpty() || at != connectors::yumdrakeServer(m_form.site);
}
QString ConnectorsController::yumdrakeHint(const QString &login) const
{
    if (moved(login)) return QStringLiteral("Enter this token again for the new server");
    const Status *s = status(login);
    if (m_form.tokenAt.contains(login) && s && s->state != State::Refused && s->state != State::Incomplete)
        return QStringLiteral("Leave empty to keep the present token");
    return {};
}
QString ConnectorsController::tokenHint() const
{
    if (m_form.service == QLatin1String("yumdrake")) return yumdrakeHint(m_form.service);
    return keepsSavedToken() ? QStringLiteral("Leave empty to keep the present token") : QString();
}
QString ConnectorsController::agentsTokenHint() const
{
    const QString hint = yumdrakeHint(QStringLiteral("yumdrake_agents"));
    // Without a login of its own the field may stay empty, unless the form was opened to make one.
    return hint.isEmpty() && m_form.opened != QLatin1String("yumdrake_agents") ? QStringLiteral("Optional") : hint;
}
bool ConnectorsController::tokenPageOffered() const
{
    return m_form.service == QLatin1String("yumdrake") && !connectors::yumdrakeServer(m_form.site).isEmpty();
}
QString ConnectorsController::tokenPageTitle() const { return connectors::tokenPageTitle(m_form.service); }
QString ConnectorsController::permissions() const { return connectors::permissions(m_form.service); }
bool ConnectorsController::offersUnchecked() const { return m_unreachable && m_form.checks; }

void ConnectorsController::open(const QString &login)
{
    close();
    // AWS has no form: there is no token to type.
    if (login == QLatin1String("aws")) { connectAws(); return; }
    const QString service = login == QLatin1String("yumdrake_agents") ? QStringLiteral("yumdrake") : login;
    const Status *s = status(login);
    Form form;
    form.service = service;
    form.savedToken = s && s->configured;
    form.mode = !form.savedToken ? "connect" : s->state == State::Refused || s->state == State::Incomplete ? "replace" : "edit";
    form.checks = !s || s->state.has_value();
    if (service == QLatin1String("jira")) {
        form.site = connectors::cleanSite(str(m_settings, "jira_base_url"));
        form.email = str(m_settings, "jira_email");
    }
    if (service == QLatin1String("yumdrake")) {
        form.opened = login;
        form.site = str(m_settings, "yumdrake_url");
        for (const char *name : {"yumdrake", "yumdrake_agents"})
            if (const Status *saved = status(QLatin1String(name)); saved && saved->configured) {
                // A login Core could not try (state unchecked, with why) holds a token that is for no server.
                const bool lacking = saved->state == State::Unchecked && !saved->problem.isEmpty();
                form.tokenAt.insert(QLatin1String(name), lacking ? QString() : connectors::yumdrakeServer(form.site));
            }
    }
    m_form = form;
    ++m_formNumber;
    emit formChanged();
}

void ConnectorsController::close()
{
    if (m_form.service.isEmpty()) return;
    m_sending.reset(); // closing its connection tells Core to drop the check
    m_checking = false;
    wipe(m_form.token);
    wipe(m_form.agentsToken);
    m_form = {};
    ++m_formNumber;
    m_failedField.clear();
    m_failure.clear();
    m_unreachable = false;
    emit formChanged();
}

void ConnectorsController::edited()
{
    // What Core said was about what was sent then.
    m_failedField.clear();
    m_failure.clear();
    m_unreachable = false;
    emit formChanged();
}

void ConnectorsController::setSite(const QString &text)
{
    // Nothing changes while a check runs: its answer is about what was sent.
    if (m_checking || m_form.service.isEmpty() || text == m_form.site) return;
    // More than one character at once is a paste; typing "https://team" is left alone until the field is left.
    const bool pasted = text.size() - m_form.site.size() > 1 && text.contains('/');
    if (m_form.service == QLatin1String("yumdrake")) {
        const QString server = pasted ? connectors::yumdrakeServer(text) : QString();
        m_form.site = server.isEmpty() ? text : server;
        m_form.done.clear();
    } else {
        m_form.site = pasted ? connectors::cleanSite(text) : text;
    }
    edited();
}

void ConnectorsController::leaveSite()
{
    if (m_checking || m_form.service.isEmpty()) return;
    const bool yumdrake = m_form.service == QLatin1String("yumdrake");
    const QString host = yumdrake ? connectors::yumdrakeServer(m_form.site) : connectors::cleanSite(m_form.site);
    // An address that is no Yumdrake's stays as it was typed, to be corrected.
    if (host == m_form.site || (yumdrake && host.isEmpty())) return;
    m_form.site = host;
    emit formChanged();
}

void ConnectorsController::setEmail(const QString &text)
{
    const QString kept = connectors::cleanToken(text);
    if (m_checking || m_form.service.isEmpty() || kept == m_form.email) return;
    m_form.email = kept;
    edited();
}

void ConnectorsController::setToken(const QString &text)
{
    QString kept = connectors::cleanToken(text);
    if (m_checking || m_form.service.isEmpty() || kept == m_form.token) return;
    wipe(m_form.token);
    m_form.token = kept;
    m_form.done.removeAll(m_form.service);
    edited();
}

void ConnectorsController::setAgentsToken(const QString &text)
{
    const QString kept = connectors::cleanToken(text);
    if (m_checking || m_form.service.isEmpty() || kept == m_form.agentsToken) return;
    wipe(m_form.agentsToken);
    m_form.agentsToken = kept;
    m_form.done.removeAll(QStringLiteral("yumdrake_agents"));
    edited();
}

QString ConnectorsController::firstEmptyField() const
{
    if (m_form.service == QLatin1String("yumdrake")) {
        if (m_form.site.trimmed().isEmpty()) return QStringLiteral("site");
        const bool agents = m_form.opened == QLatin1String("yumdrake_agents");
        const QString field = agents ? QStringLiteral("agents_token") : QStringLiteral("token");
        // The login the form was opened from needs its token, unless it has one. Otherwise each works without the other.
        const bool needed = m_form.mode != QLatin1String("edit") || (m_form.token.isEmpty() && m_form.agentsToken.isEmpty());
        return needed && (agents ? m_form.agentsToken : m_form.token).isEmpty() ? field : QString();
    }
    for (const QString &field : formFields()) {
        if (field == QLatin1String("site") && connectors::cleanSite(m_form.site).isEmpty()) return field;
        if (field == QLatin1String("email") && m_form.email.isEmpty()) return field;
        if (field == QLatin1String("token") && m_form.token.isEmpty()) return field;
    }
    return {};
}

bool ConnectorsController::canSubmit() const
{
    if (m_form.service.isEmpty()) return false;
    if (m_form.service == QLatin1String("yumdrake")) {
        if (m_form.site.trimmed().isEmpty()) return false;
        if (m_form.mode != QLatin1String("edit"))
            return !(m_form.opened == QLatin1String("yumdrake_agents") ? m_form.agentsToken : m_form.token).isEmpty();
        // With nothing new typed the saved logins are checked: every one of them must still have a token for this server.
        if (typed(QStringLiteral("yumdrake")) || typed(QStringLiteral("yumdrake_agents"))) return true;
        return !m_form.tokenAt.isEmpty() && !moved(QStringLiteral("yumdrake")) && !moved(QStringLiteral("yumdrake_agents"));
    }
    const QString missing = firstEmptyField();
    return missing.isEmpty() || (missing == QLatin1String("token") && keepsSavedToken());
}

bool ConnectorsController::typed(const QString &login) const
{
    return !(login == QLatin1String("yumdrake") ? m_form.token : m_form.agentsToken).isEmpty() && !m_form.done.contains(login);
}

void ConnectorsController::openTokenPage()
{
    if (m_form.service == QLatin1String("yumdrake")) {
        const QString server = connectors::yumdrakeServer(m_form.site);
        if (!server.isEmpty()) emit openLink(server + "/cli", server);
    } else if (!m_form.service.isEmpty()) {
        emit openLink(connectors::tokenPage(m_form.service).toString(QUrl::FullyEncoded));
    }
}

void ConnectorsController::submit(bool unchecked)
{
    if (m_checking || !canSubmit()) return;
    leaveSite();
    if (m_form.service == QLatin1String("yumdrake")) { submitYumdrake(unchecked); return; }
    QJsonObject params{{"name", m_form.service}, {"unchecked", unchecked}};
    if (!m_form.token.isEmpty()) params.insert("token", m_form.token);
    if (m_form.service == QLatin1String("jira")) {
        params.insert("site", m_form.site);
        params.insert("email", m_form.email);
    }
    m_failedField.clear();
    m_failure.clear();
    m_unreachable = false;
    m_checking = true;
    emit formChanged();
    m_sending = std::make_unique<OneShotCall>(m_socketPath(), QLatin1String(method::ConnectorsConnect), params, m_timeout);
    connect(m_sending.get(), &OneShotCall::done, this, [this, params](const RpcResult &r) {
        m_sending.release()->deleteLater();
        if (!r.ok && r.errorCode == error_code::MethodNotFound) connectOnOlderCore(params, r);
        else finished(r);
    });
}

void ConnectorsController::submitYumdrake(bool unchecked)
{
    m_failedField.clear();
    m_failure.clear();
    m_unreachable = false;
    const QString server = connectors::yumdrakeServer(m_form.site);
    if (server.isEmpty()) {
        m_failedField = QStringLiteral("site");
        m_failure = QStringLiteral("Use an https address. http works only for localhost.");
        emit formChanged();
        emit refused(m_failedField);
        return;
    }
    // The logins with a typed token, the owner's first; with none typed, the saved ones are checked. What was saved a
    // moment ago is not sent again: unchecked, it would undo that check.
    QStringList logins;
    const bool nothing = m_form.token.isEmpty() && m_form.agentsToken.isEmpty();
    for (const char *name : {"yumdrake", "yumdrake_agents"}) {
        const QString login = QLatin1String(name);
        if (typed(login) || (nothing && m_form.tokenAt.contains(login))) logins << login;
    }
    if (logins.isEmpty()) { finishYumdrake(); return; }
    m_checking = true;
    emit formChanged();
    sendLogins(logins, server, unchecked);
}

/// Not done while a saved login still has no token for the server of the form.
void ConnectorsController::finishYumdrake()
{
    for (const char *name : {"yumdrake", "yumdrake_agents"}) {
        const QString login = QLatin1String(name);
        if (!moved(login)) continue;
        m_checking = false;
        m_failedField = login == QLatin1String("yumdrake") ? QStringLiteral("token") : QStringLiteral("agents_token");
        m_failure = connectors::loginName(login) + ": Enter this token again for the new server.";
        emit formChanged();
        emit refused(m_failedField);
        return;
    }
    close();
}

void ConnectorsController::sendLogins(QStringList logins, const QString &server, bool unchecked)
{
    const QString login = logins.takeFirst();
    const bool mine = login == QLatin1String("yumdrake");
    const QString token = mine ? m_form.token : m_form.agentsToken;
    QJsonObject params{{"name", login}, {"site", server}, {"unchecked", unchecked}};
    if (!token.isEmpty()) params.insert("token", token);
    m_sending = std::make_unique<OneShotCall>(m_socketPath(), QLatin1String(method::ConnectorsConnect), params, m_timeout);
    connect(m_sending.get(), &OneShotCall::done, this, [this, logins, server, unchecked, login, mine](const RpcResult &r) {
        m_sending.release()->deleteLater();
        if (r.ok) {
            apply(r.result.toObject());
            m_form.done << login;
            m_form.tokenAt.insert(login, server);
            emit settingsStale();
            if (logins.isEmpty()) finishYumdrake();
            else sendLogins(logins, server, unchecked);
            return;
        }
        m_checking = false;
        // The longer token first: one may hold the other.
        const bool mineLonger = m_form.token.size() >= m_form.agentsToken.size();
        m_failure = connectors::loginName(login) + ": "
            + connectors::withoutToken(connectors::withoutToken(r.errorMessage, mineLonger ? m_form.token : m_form.agentsToken),
                                       mineLonger ? m_form.agentsToken : m_form.token);
        if (r.errorCode == error_code::ConnectorRefused)
            m_failedField = str(r.errorData.toObject(), "field") == QLatin1String("site") ? QStringLiteral("site")
                : mine ? QStringLiteral("token") : QStringLiteral("agents_token");
        m_unreachable = r.errorCode == error_code::ConnectorUnreachable;
        emit formChanged();
        if (!m_failedField.isEmpty()) emit refused(m_failedField);
    });
}

/// The answer to the open form.
void ConnectorsController::finished(const RpcResult &r)
{
    if (r.ok) {
        apply(r.result.toObject());
        close();
        emit settingsStale();
        return;
    }
    m_checking = false;
    m_failure = connectors::withoutToken(r.errorMessage, m_form.token);
    if (r.errorCode == error_code::ConnectorRefused)
        m_failedField = connectors::fieldOf(m_form.service, str(r.errorData.toObject(), "field"));
    m_unreachable = r.errorCode == error_code::ConnectorUnreachable;
    emit formChanged();
    if (!m_failedField.isEmpty()) emit refused(m_failedField);
}

/// A Core without connectors.connect saves without asking the service: the token, then the settings the card owns.
void ConnectorsController::connectOnOlderCore(const QJsonObject &params, const RpcResult &missing)
{
    const quint64 form = m_formNumber;
    const QString name = str(params, "name"), token = str(params, "token");
    // Cancelled meanwhile: nothing more is sent.
    auto step = [this, form](const char *method, const QJsonObject &sent, std::function<void(const QJsonValue &)> then) {
        m_rpc(QLatin1String(method), sent, [this, form, then](const RpcResult &r) {
            if (form != m_formNumber) return;
            if (!r.ok) finished(r);
            else then(r.result);
        });
    };
    auto listed = [this, step, name, missing] {
        step(method::ConnectorsList, {}, [this, name, missing](const QJsonValue &v) {
            for (const auto &x : v.toArray())
                if (str(x.toObject(), "name") == name) { finished({true, x, 0, {}, {}}); return; }
            finished(missing);
        });
    };
    auto settings = [step, params, name, listed] {
        step(method::SettingsGet, {}, [step, params, name, listed](const QJsonValue &v) {
            const QJsonObject stored = v.toObject();
            QJsonObject wanted = stored;
            if (params.contains("site")) wanted.insert("jira_base_url", "https://" + str(params, "site"));
            if (params.contains("email")) wanted.insert("jira_email", str(params, "email"));
            QJsonArray sources = wanted.value("enabled_sources").toArray();
            if (connectors::isSource(name) && !sources.contains(name)) sources.append(name);
            wanted.insert("enabled_sources", sources);
            // The whole object: such a Core may store what it is sent as all of the settings.
            if (wanted == stored) listed();
            else step(method::SettingsSave, {{"settings", wanted}}, [listed](const QJsonValue &) { listed(); });
        });
    };
    if (token.isEmpty()) settings();
    else step(method::ConnectorsSetToken, {{"name", name}, {"token", token}}, [settings](const QJsonValue &) { settings(); });
}

// ---- AWS ----------------------------------------------------------------------------------------------

void ConnectorsController::setAwsSupported(bool supported)
{
    if (supported == m_awsSupported) return;
    m_awsSupported = supported;
    m_awsSending.reset();
    m_aws = {};
    m_awsError.clear();
    m_awsFailure.clear();
    m_awsCommand.clear();
    m_awsAt = m_awsAsked;
    emit changed();
    refreshAws();
}

void ConnectorsController::awsSaved(const QJsonObject &before)
{
    const QJsonArray was = before.value("profiles").toArray(), now = m_settings.value("aws").toObject().value("profiles").toArray();
    for (const auto &x : now) {
        if (was.contains(x)) continue;
        const QJsonObject choice = x.toObject();
        for (auto &p : m_aws.list)
            if (p.name == choice.value("name").toString()) p.on = choice.value("on").toBool();
    }
    m_awsAt = m_awsAsked; // an answer that was asked for before the save says nothing of it
    emit changed();
    refreshAws();
}

void ConnectorsController::refreshAws()
{
    if (!m_awsSupported) return;
    const quint64 mine = ++m_awsAsked;
    m_rpc(QLatin1String(method::AwsProfiles), {}, [this, mine](const RpcResult &r) {
        if (mine <= m_awsAt || !m_awsSupported) return;
        m_awsAt = mine;
        if (r.ok) {
            m_aws = connectors::AwsProfiles::fromJson(r.result.toObject());
            m_awsError.clear();
        } else {
            // What was known stays on screen.
            m_awsError = QStringLiteral("Core did not answer.");
        }
        emit changed();
    });
}

void ConnectorsController::connectAws()
{
    if (m_awsSending) return;
    m_awsFailure.clear();
    m_awsCommand.clear();
    // Each profile that is on is asked, one after the other: longer than one service takes.
    m_awsSending = std::make_unique<OneShotCall>(m_socketPath(), QLatin1String(method::ConnectorsConnect),
                                                 QJsonObject{{"name", "aws"}}, m_timeout * 4);
    connect(m_awsSending.get(), &OneShotCall::done, this, [this](const RpcResult &r) {
        m_awsSending.release()->deleteLater();
        if (r.ok) {
            apply(r.result.toObject());
            emit settingsStale();
            refreshAws();
            return;
        }
        m_awsFailure = r.errorMessage;
        m_awsCommand = str(r.errorData.toObject(), "command");
        emit changed();
    });
    emit changed();
}

void ConnectorsController::cancelAws()
{
    if (!m_awsSending) return;
    m_awsSending.reset(); // closing its connection tells Core to drop the check
    emit changed();
}

QVariantMap ConnectorsController::awsState() const
{
    const connectors::Status *entry = status(QStringLiteral("aws"));
    return {{"connected", entry && entry->state == connectors::State::Connected}, {"loaded", m_aws.loaded}, {"none", m_aws.loaded && m_aws.list.isEmpty()}, {"error", m_awsError},
            {"interval", connectors::awsRoundSentence(m_aws.roundSeconds)},
            {"schedule", m_aws.list.isEmpty() ? QString()
                 : connectors::awsCostSentence(m_aws, m_settings.value("aws").toObject().value("costs").toBool(true),
                                               QDateTime::currentDateTimeUtc(), QTimeZone::systemTimeZone())}};
}

bool ConnectorsController::awsSource() const
{
    return m_awsSupported && sourcesOf(m_settings).contains(QStringLiteral("aws"));
}

QVariantList ConnectorsController::awsLogins() const
{
    QVariantList out;
    if (!awsSource()) return out;
    for (const QString &command : connectors::awsCommands(m_aws, status(QStringLiteral("aws"))))
        out << QVariantMap{{"command", command}, {"line", connectors::awsLoginLine(command)}};
    return out;
}

QVariantMap ConnectorsController::awsSetting(const QVariantMap &stored) const
{
    return connectors::awsSetting(QJsonObject::fromVariantMap(stored)).toVariantMap();
}

QVariantMap ConnectorsController::awsView(const QVariantMap &draft, const QVariantMap &stored) const
{
    const QJsonObject mine = connectors::awsSetting(QJsonObject::fromVariantMap(draft)),
                      theirs = connectors::awsSetting(QJsonObject::fromVariantMap(stored));
    QVariantList profiles, costs;
    for (const auto &row : connectors::awsRows(m_aws, mine, theirs))
        profiles << QVariantMap{{"name", row.name}, {"account", row.account}, {"on", row.on},
                                {"lines", row.sameAs.isEmpty() ? row.account : row.account + '\n' + row.sameAs},
                                {"problem", row.problem}, {"command", row.command}};
    for (const auto &row : connectors::awsCostRows(m_aws, mine, theirs))
        costs << QVariantMap{{"name", row.name}, {"checked", row.checked}, {"last", row.last}};
    QStringList commands;
    for (const auto &p : m_aws.list)
        if (!p.command.isEmpty()) commands << p.command;
    return {{"profiles", profiles}, {"costs", costs}, {"commands", commands}, {"costsIdle", connectors::awsCostsIdle(m_aws, mine, theirs)}, {"regions", connectors::awsRegionsText(mine, theirs, m_aws)},
            {"tagMissing", mine.value("alarms").toBool() && mine.value("tag_key").toString().isEmpty()}};
}

QVariantMap ConnectorsController::awsWith(const QVariantMap &draft, const QString &key, const QVariant &value) const
{
    QJsonObject out = QJsonObject::fromVariantMap(draft);
    // A pasted space would be a tag that no alarm has.
    out.insert(key, value.typeId() == QMetaType::QString ? QJsonValue(value.toString().trimmed()) : QJsonValue::fromVariant(value));
    return out.toVariantMap();
}

QVariantMap ConnectorsController::awsWithProfile(const QVariantMap &draft, const QVariantMap &stored, const QString &name, bool on) const
{
    return connectors::awsWithProfile(QJsonObject::fromVariantMap(draft), QJsonObject::fromVariantMap(stored), m_aws, name, on).toVariantMap();
}

QVariantMap ConnectorsController::awsWithCostProfile(const QVariantMap &draft, const QVariantMap &stored, const QString &name, bool on) const
{
    return connectors::awsWithCostProfile(QJsonObject::fromVariantMap(draft), QJsonObject::fromVariantMap(stored), m_aws, name, on).toVariantMap();
}

QVariantMap ConnectorsController::awsWithRegions(const QVariantMap &draft, const QVariantMap &stored, const QString &text) const
{
    return connectors::awsWithRegions(QJsonObject::fromVariantMap(draft), QJsonObject::fromVariantMap(stored), m_aws, text).toVariantMap();
}

QVariant ConnectorsController::awsAmount(const QString &text) const
{
    const auto amount = connectors::awsAmount(text, QLocale());
    return amount ? QVariant(*amount) : QVariant();
}

// ---- the cards ----------------------------------------------------------------------------------------

void ConnectorsController::check(const QString &service)
{
    if (m_checkingCards.contains(service)) return;
    m_checkingCards.insert(service);
    emit changed();
    m_rpc(QLatin1String(method::ConnectorsCheck), {{"name", service}}, [this, service](const RpcResult &r) {
        m_checkingCards.remove(service);
        if (r.ok) apply(r.result.toObject());
        else { emit changed(); emit failed(r.errorMessage); }
    });
}

void ConnectorsController::disconnectService(const QString &service)
{
    m_rpc(QLatin1String(method::ConnectorsDisconnect), {{"name", service}}, [this](const RpcResult &r) {
        if (!r.ok) { emit failed(r.errorMessage); return; }
        apply(r.result.toObject());
        emit settingsStale();
    });
}

QString ConnectorsController::disconnectMessage(const QString &service) const
{
    if (service == QLatin1String("jira")) return QStringLiteral("The token is deleted and Jira is turned off. Site, email and JQL are kept. Items in the Inbox stay.");
    if (service == QLatin1String("yumdrake"))
        return QStringLiteral("Your token is deleted and failed runs leave the Inbox. Agents keep their own login.");
    if (service == QLatin1String("yumdrake_agents"))
        return QStringLiteral("The agents' token is deleted. Agents that are started or resumed from now on do not get it. The Inbox stays.");
    if (service == QLatin1String("aws")) return QStringLiteral("AWS is turned off. Nothing is deleted, and your AWS configuration is not changed.");
    if (service == QLatin1String("onepassword")) return QStringLiteral("The token is deleted. Credentials stored in 1Password cannot be read until you connect again.");
    return "The token is deleted and " + connectors::title(service) + " is turned off. Items in the Inbox stay.";
}

void ConnectorsController::testQuery(const QString &jql)
{
    const quint64 mine = ++m_testNumber;
    m_testing = true;
    m_testCount.clear();
    m_testError.clear();
    emit queryChanged();
    m_rpc(QLatin1String(method::ConnectorsTestQuery), {{"jql", connectors::jqlOrDefault(jql)}}, [this, mine](const RpcResult &r) {
        // An answer counts only while the query it was asked for is still the one shown.
        if (mine != m_testNumber) return;
        m_testing = false;
        if (r.ok) m_testCount = connectors::ticketCount(r.result.toObject().value("count").toInt());
        else m_testError = r.errorMessage;
        emit queryChanged();
    });
}

void ConnectorsController::queryEdited()
{
    if (!m_testing && m_testCount.isEmpty() && m_testError.isEmpty()) return;
    ++m_testNumber;
    m_testing = false;
    m_testCount.clear();
    m_testError.clear();
    emit queryChanged();
}

void ConnectorsController::focus(const QString &login)
{
    // Both Yumdrake logins are on one card.
    const QString service = login == QLatin1String("yumdrake_agents") ? QStringLiteral("yumdrake") : login;
    if (m_focused == service) return;
    m_focused = service;
    emit focusedChanged();
}

QString ConnectorsController::noticeService(const QString &connector, const QString &title) const
{
    if (!connector.isEmpty()) return connector;
    for (const QString &service : connectors::services())
        if (connectors::isSource(service) && title.startsWith(connectors::title(service))) return service;
    const auto rows = problems();
    return rows.isEmpty() ? QString() : rows.first().toMap().value("service").toString();
}

} // namespace sy
