#include "models/tunnels.h"

#include <QDateTime>
#include <QJsonArray>

#include "models/question.h"
#include "models/questionscontroller.h"

namespace sy {

namespace {
QString line(const QJsonValue &v) { return v.toString().simplified(); }
/// Ports a browser is likely to be wanted for.
bool web(int port) { return QList<int>{80, 443, 3000, 3001, 4000, 4200, 5000, 5173, 8000, 8080, 8081, 8443, 8888, 9000, 9090}.contains(port); }
QString addressOf(const QJsonObject &t) { return "127.0.0.1:" + QString::number(t.value("local_port").toInt()); }
QString nameOf(const QJsonObject &t)
{
    const QString name = line(t.value("name"));
    return name.isEmpty() ? line(t.value("target_host")) + ':' + QString::number(t.value("target_port").toInt()) : name;
}
}

TunnelsController::TunnelsController(RpcFunction rpc, QuestionsController *terminals, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_terminals(terminals), m_rows(this) {}

void TunnelsController::setSupported(bool on)
{
    m_supported = on;
    if (on) read();
    else take({});
    emit changed();
}

void TunnelsController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    if (shown) {
        read();
        return;
    }
    ++m_visit; // nothing opens a browser after the owner has gone
    m_wantPort = 0;
    m_problem.clear();
    m_said.clear();
}

void TunnelsController::read()
{
    if (!m_supported || !m_shown) return;
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("tunnels.list"), {}, [this, asked](const RpcResult &r) {
        if (asked <= m_taken) return;
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        m_taken = asked;
        take(r.result.toObject());
    });
}

void TunnelsController::send(const QString &method, const QJsonObject &params, bool form)
{
    m_problem.clear();
    m_said.clear();
    emit changed();
    const int asked = ++m_asked;
    m_rpc(method, params, [this, asked, form](const RpcResult &r) {
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        if (form) emit opened();
        if (asked <= m_taken) return;
        m_taken = asked;
        take(r.result.toObject());
    });
}

void TunnelsController::take(const QJsonObject &answer)
{
    m_answer = answer;
    QList<PlanRows::Row> rows;
    for (const bool earlier : {false, true}) {
        for (const auto &value : answer.value(earlier ? "earlier" : "open").toArray()) {
            const QJsonObject t = value.toObject();
            const QString id = t.value("id").toString(), state = t.value("state").toString();
            const int local = t.value("local_port").toInt(), port = t.value("target_port").toInt();
            // Core may still pick another local port until it is open.
            const bool live = !earlier && state == "open";
            const QString route = (live && local ? addressOf(t) + " \u2192 " : QString()) + line(t.value("target_host")) + ':' + QString::number(port)
                                  + " through " + line(t.value("host"));
            QString words = state;
            const QDateTime since = QDateTime::fromString(t.value("since").toString(), Qt::ISODateWithMs);
            if (state == "open" && since.isValid()) words = "open since " + since.toLocalTime().toString(QStringLiteral("HH:mm"));
            // No count while the host is away: nothing is tried then.
            if (state == "reconnecting")
                words = t.contains("tries") ? QStringLiteral("reconnecting, try %1").arg(t.value("tries").toInt())
                                            : "waits for the connection to " + line(t.value("host"));
            if (earlier) words.clear();
            // On an open one, the last connection the far end did not take.
            const QString under = line(t.value("reason"));
            rows << PlanRows::Row{id, {{"id", id}, {"name", nameOf(t)}, {"route", route}, {"state", state}, {"words", words},
                                       {"under", under}, {"earlier", earlier}, {"live", live},
                                       {"web", live && web(port)}, {"first", false}}};
        }
    }
    for (auto &row : rows)
        if (row.data.value("earlier").toBool()) {
            row.data.insert("first", true); // "Earlier" stands above it
            break;
        }
    m_rows.set(rows);
    emit changed();
    settle();
}

QString TunnelsController::idOf(const QString &host, const QString &target, int port) const
{
    for (const auto &value : m_answer.value("open").toArray()) {
        const QJsonObject t = value.toObject();
        if (t.value("host").toString() == host && t.value("target_host").toString() == target && t.value("target_port").toInt() == port)
            return t.value("id").toString();
    }
    return {};
}

// The server waited for: its page once the tunnel is open, or why it is not.
void TunnelsController::settle()
{
    if (!m_wantPort) return;
    const QString id = idOf(m_wantHost, m_wantTarget, m_wantPort);
    const QString state = byId(id).value("state").toString();
    if (state == "open") {
        m_wantPort = 0;
        const QJsonObject t = byId(id);
        if (web(t.value("target_port").toInt())) openWeb(id);
        else say("Reachable here at " + addressOf(t) + '.'); // a database has no page
    } else if (state == "lost") {
        m_wantPort = 0;
        m_problem = line(byId(id).value("reason"));
        emit changed();
    }
}

void TunnelsController::openHere(const QString &host, const QString &target, int port)
{
    m_problem.clear();
    m_said.clear();
    m_wantPort = 0;
    emit changed();
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("tunnels.open"), {{"host", host}, {"target_host", target}, {"target_port", port}},
          [this, asked, visit = m_visit, host, target, port](const RpcResult &r) {
        if (!r.ok) {
            m_problem = r.errorMessage;
            emit changed();
            return;
        }
        if (visit == m_visit) m_wantHost = host, m_wantTarget = target, m_wantPort = port;
        if (asked <= m_taken) return settle();
        m_taken = asked;
        take(r.result.toObject());
    });
}

QJsonObject TunnelsController::byId(const QString &id) const
{
    for (const char *list : {"open", "earlier"})
        for (const auto &value : m_answer.value(list).toArray())
            if (value.toObject().value("id").toString() == id) return value.toObject();
    return {};
}

QStringList TunnelsController::notes() const
{
    QStringList out;
    for (const auto &note : m_answer.value("notes").toArray()) out << line(note);
    return out;
}

void TunnelsController::say(const QString &what)
{
    m_said = what;
    emit changed();
}

bool TunnelsController::openTunnel(const QString &host, const QString &target, const QString &port, const QString &local, const QString &name)
{
    const auto number = [](const QString &text) {
        bool ok = false;
        const int n = text.trimmed().toInt(&ok);
        return ok && n >= 1 && n <= 65535 ? n : 0;
    };
    const int to = number(port), from = number(local);
    if (host.isEmpty() || !to || (!local.trimmed().isEmpty() && !from)) {
        m_problem = host.isEmpty() ? QStringLiteral("Choose a host.") : QStringLiteral("A port is a number from 1 to 65535.");
        emit changed();
        return false;
    }
    QJsonObject params{{"host", host}, {"target_port", to}};
    if (!target.trimmed().isEmpty()) params.insert("target_host", target.trimmed());
    if (from) params.insert("local_port", from);
    if (!name.trimmed().isEmpty()) params.insert("name", name.trimmed());
    // Core gives a target that has a tunnel no second one.
    const QString there = from ? QString() : idOf(host, params.value("target_host").toString("127.0.0.1"), to);
    send(QStringLiteral("tunnels.open"), params, true);
    if (!there.isEmpty() && byId(there).value("state").toString() != "lost") say(nameOf(byId(there)) + " is there already.");
    return true;
}

void TunnelsController::reopen(const QString &id)
{
    const QJsonObject t = byId(id);
    if (t.isEmpty()) return;
    openTunnel(t.value("host").toString(), t.value("target_host").toString(), QString::number(t.value("target_port").toInt()),
               t.value("local_port").toInt() ? QString::number(t.value("local_port").toInt()) : QString(), t.value("name").toString());
}

void TunnelsController::close(const QString &id) { send(QStringLiteral("tunnels.close"), {{"id", id}}); }
void TunnelsController::forget(const QString &id) { send(QStringLiteral("tunnels.forget"), {{"id", id}}); }

void TunnelsController::openWeb(const QString &id)
{
    const QJsonObject t = byId(id);
    const int port = t.value("target_port").toInt();
    if (t.value("state").toString() != "open") return;
    emit linkRequested((port == 443 || port == 8443 ? "https://" : "http://") + addressOf(t));
}

void TunnelsController::copy(const QString &id)
{
    const QJsonObject t = byId(id);
    if (t.value("state").toString() != "open" || !t.value("local_port").toInt()) return;
    emit copyRequested(addressOf(t));
    say(QStringLiteral("Copied ") + addressOf(t) + '.');
}

void TunnelsController::tell(const QString &id, const QString &session)
{
    const QJsonObject t = byId(id);
    if (t.value("state").toString() != "open" || !t.value("local_port").toInt()) return;
    if (m_terminals->lineStands(session)) {
        say(QuestionsController::lineStandsText());
        return;
    }
    const quint64 seen = m_terminals->inputsOf(session);
    const quint64 terminal = m_terminals->reserve(session);
    if (terminal == 0) {
        say(QStringLiteral("This agent's terminal cannot be typed into now. Nothing was sent."));
        return;
    }
    const QString text = nameOf(t) + " is reachable at " + addressOf(t) + '.';
    m_terminals->typeMessage(session, terminal, {{TerminalStep::Type::Paste, text}}, seen, [this](const QString &problem) {
        say(problem.isEmpty() ? QStringLiteral("Put into the agent's message field. You send it.") : problem);
    });
}

} // namespace sy
