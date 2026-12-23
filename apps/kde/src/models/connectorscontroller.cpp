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

ConnectorsController::~ConnectorsController() { wipe(m_form.token); }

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
        QVariantMap card{{"title", connectors::title(service)}, {"loaded", false}, {"actions", QVariantList()}, {"checking", m_checkingCards.contains(service)}};
        if (const Status *s = status(service)) {
            const auto c = connectors::card(service, *s, now, QTimeZone::systemTimeZone());
            QVariantList actions;
            for (const QString &a : c.actions) {
                const QString label = connectors::actionTitle(a);
                const QString name = a == QLatin1String("again") || a == QLatin1String("now") ? label + ": " + connectors::title(service)
                                                                                              : label + " " + connectors::title(service);
                actions << QVariantMap{{"id", a}, {"title", label}, {"name", name}};
            }
            card.insert("loaded", true);
            card.insert("shape", c.shape);
            card.insert("words", c.words);
            card.insert("note", c.note);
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
        emit loadFailed({});
        emit changed();
    });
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
QString ConnectorsController::tokenHint() const { return keepsSavedToken() ? QStringLiteral("Leave empty to keep the present token") : QString(); }
QString ConnectorsController::tokenPageTitle() const { return connectors::tokenPageTitle(m_form.service); }
QString ConnectorsController::permissions() const { return connectors::permissions(m_form.service); }
bool ConnectorsController::offersUnchecked() const { return m_unreachable && m_form.checks; }

void ConnectorsController::open(const QString &service)
{
    close();
    const Status *s = status(service);
    Form form;
    form.service = service;
    form.savedToken = s && s->configured;
    form.mode = !form.savedToken ? "connect" : s->state == State::Refused || s->state == State::Incomplete ? "replace" : "edit";
    form.checks = !s || s->state.has_value();
    if (service == QLatin1String("jira")) {
        form.site = connectors::cleanSite(str(m_settings, "jira_base_url"));
        form.email = str(m_settings, "jira_email");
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
    m_form.site = pasted ? connectors::cleanSite(text) : text;
    edited();
}

void ConnectorsController::leaveSite()
{
    if (m_checking || m_form.service.isEmpty()) return;
    const QString host = connectors::cleanSite(m_form.site);
    if (host == m_form.site) return;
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
    edited();
}

QString ConnectorsController::firstEmptyField() const
{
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
    const QString missing = firstEmptyField();
    return missing.isEmpty() || (missing == QLatin1String("token") && keepsSavedToken());
}

void ConnectorsController::openTokenPage()
{
    if (!m_form.service.isEmpty()) emit openLink(connectors::tokenPage(m_form.service).toString(QUrl::FullyEncoded));
}

void ConnectorsController::submit(bool unchecked)
{
    if (m_checking || !canSubmit()) return;
    leaveSite();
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

void ConnectorsController::focus(const QString &service)
{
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
