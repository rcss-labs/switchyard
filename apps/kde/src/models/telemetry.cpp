#include "models/telemetry.h"

#include <QClipboard>
#include <QDateTime>
#include <QGuiApplication>
#include <QJsonArray>
#include <QLocale>

#include "client/wire.h"

namespace sy {

namespace {
/// How often the status is asked for while the page is shown.
constexpr int kEveryMs = 10000;
/// How much of a preview is put on screen: a text of a megabyte in one line holds the window for a second. A request
/// with a few hundred figures is below this.
constexpr int kShownBody = 100'000;

/// "14:05:10", with the day before it when that is not today.
QString when(const QJsonValue &time)
{
    const QDateTime at = QDateTime::fromString(time.toString(), Qt::ISODateWithMs).toLocalTime();
    if (!at.isValid()) return {};
    return QLocale(QLocale::English).toString(at, at.date() == QDate::currentDate() ? QStringLiteral("HH:mm:ss") : QStringLiteral("d MMM HH:mm:ss"));
}

QString lineOf(const QJsonObject &status)
{
    const QString state = status.value("state").toString();
    if (state.isEmpty()) return {};
    if (state == QLatin1String("off")) return QStringLiteral("Off. Nothing is sent.");
    const bool waiting = state == QLatin1String("waiting");
    QStringList parts;
    if (waiting) parts << QStringLiteral("Waiting to send again");
    else if (state == QLatin1String("problem")) parts << QStringLiteral("Not accepted");
    else if (state != QLatin1String("ok")) parts << shownText(state); // a word of a newer Core, as it came
    if (const QString sent = when(status.value("last_sent_at")); !sent.isEmpty()) {
        const int figures = status.value("figures").toInt();
        parts << (parts.isEmpty() ? QStringLiteral("Last sent ") : QStringLiteral("last sent ")) + sent
              << QStringLiteral("%1 %2").arg(figures).arg(figures == 1 ? QStringLiteral("figure") : QStringLiteral("figures"));
    }
    // A 200 says that the collector took the request, not that anything was stored.
    if (const QString answer = shownText(status.value("last_answer").toString()); !answer.isEmpty()) parts << QStringLiteral("the collector said ") + answer;
    if (const QString next = when(status.value("next_try_at")); !next.isEmpty()) parts << QStringLiteral("next try ") + next;
    if (parts.isEmpty()) return QStringLiteral("On. Nothing was sent yet.");
    return parts.join(QStringLiteral(" \u00b7 "));
}

/// {agent, says, leaves} of one entry of `tools`.
QVariantMap toolOf(const QJsonObject &tool)
{
    const QString agent = tool.value("agent").toString(), why = shownText(tool.value("why").toString());
    QString says = tool.value("sends_itself").toBool() ? QStringLiteral("Sends its own") : QStringLiteral("Does not send its own");
    if (!why.isEmpty()) says += QStringLiteral(" (%1)").arg(why);

    QStringList words;
    for (const auto &value : tool.value("leaves").toArray()) {
        const QString leaves = value.toString();
        if (leaves != QLatin1String("tool_calls")) words << shownText(leaves);
        // With Claude Code the word stands for its subagents too.
        else words << (agent == QLatin1String("claude") ? QStringLiteral("tool calls and subagents") : QStringLiteral("tool calls"));
    }
    QString left;
    if (!words.isEmpty()) {
        const QString last = words.takeLast();
        left = (words.isEmpty() ? last : words.join(QStringLiteral(", ")) + QStringLiteral(" and ") + last) + QStringLiteral(" left out");
        left[0] = left.at(0).toUpper();
    }
    return {{"agent", shownText(agent)}, {"says", says}, {"leaves", left}};
}
}

TelemetryController::TelemetryController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : Instrument(std::move(rpc), std::move(session), parent)
{
    m_timer.setInterval(kEveryMs);
    connect(&m_timer, &QTimer::timeout, this, &TelemetryController::reload);
}

QVariantMap TelemetryController::view() const
{
    QVariantMap claude, codex;
    QVariantList others;
    for (const auto &value : m_status.value("tools").toArray()) {
        const QJsonObject tool = value.toObject();
        const QString agent = tool.value("agent").toString();
        if (agent == QLatin1String("claude")) claude = toolOf(tool);
        else if (agent == QLatin1String("codex")) codex = toolOf(tool);
        else others << toolOf(tool);
    }
    return {{"error", m_error},
            {"state", m_status.value("state").toString()},
            {"line", lineOf(m_status)},
            {"problem", shownText(m_status.value("problem").toString())},
            {"withoutNames", m_status.value("without_names").toBool()},
            {"claude", claude},
            {"codex", codex},
            {"others", others},
            {"testing", m_testing},
            {"answer", m_answer}};
}

QVariantMap TelemetryController::preview() const
{
    return {{"building", m_building}, {"body", m_body.left(kShownBody)}, {"cut", m_body.size() > kShownBody}, {"path", m_path}, {"error", m_previewError}};
}

void TelemetryController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    if (!shown) return m_timer.stop();
    m_timer.start();
    // What another app stored meanwhile; before the status, so that its answer is here when the status is.
    if (m_supported) fetchSettings();
    reload();
}

void TelemetryController::reload()
{
    if (!m_shown || !m_supported) return;
    const int asked = ++m_asked;
    m_rpc(QLatin1String(method::TelemetryStatus), {}, [this, asked](const RpcResult &r) {
        if (asked != m_asked) return;
        m_error = r.ok ? QString() : shownText(r.errorMessage);
        if (r.ok) m_status = r.result.toObject();
        bump();
    });
}

void TelemetryController::readSettings()
{
    fetchSettings([this](const RpcResult &r) { emit read(r.ok, shownText(r.errorMessage)); });
}

void TelemetryController::fetchSettings(std::function<void(const RpcResult &)> then)
{
    m_rpc(QLatin1String(method::SettingsGet), {}, [this, then](const RpcResult &r) {
        if (r.ok) emit stored(r.result.toObject());
        if (then) then(r);
    });
}

void TelemetryController::save(const QVariantMap &telemetry)
{
    const QJsonObject settings{{"telemetry", QJsonObject::fromVariantMap(telemetry)}};
    m_rpc(QLatin1String(method::SettingsSave), {{"settings", settings}}, [this](const RpcResult &r) {
        if (r.ok) {
            emit stored(r.result.toObject());
            // What was tested was the address as it was.
            ++m_tested;
            m_testing = false;
            m_answer.clear();
            bump();
            reload();
        }
        emit answered(r.ok, shownText(r.errorMessage), r.errorCode == error_code::InvalidParams);
    });
}

void TelemetryController::test()
{
    if (m_testing) return;
    m_testing = true;
    m_answer.clear();
    bump();
    const int asked = ++m_tested;
    m_rpc(QLatin1String(method::TelemetryTest), {}, [this, asked](const RpcResult &r) {
        if (asked != m_tested) return;
        m_testing = false;
        const QJsonObject tested = r.result.toObject();
        const QString answer = shownText(r.ok ? tested.value("answer").toString() : r.errorMessage);
        m_answer = (r.ok && tested.value("ok").toBool() ? QStringLiteral("The collector said ") : QStringLiteral("The test failed: ")) + answer;
        bump();
        reload();
    });
}

void TelemetryController::showPreview()
{
    m_building = true;
    m_body.clear();
    m_path.clear();
    m_previewError.clear();
    emit previewChanged();
    const int asked = ++m_previewed;
    m_rpc(QLatin1String(method::TelemetryPreview), {}, [this, asked](const RpcResult &r) {
        if (asked != m_previewed) return;
        m_building = false;
        m_body = r.result.toObject().value("body").toString(); // as it came: it is what would be sent
        m_path = shownText(r.result.toObject().value("path").toString());
        if (!r.ok) m_previewError = shownText(r.errorMessage);
        emit previewChanged();
    });
}

void TelemetryController::copyPreview() const { QGuiApplication::clipboard()->setText(m_body); }

} // namespace sy
