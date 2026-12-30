#include "models/servers.h"

#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QJsonArray>
#include <QTemporaryFile>
#include <QTimer>
#include <unistd.h>

namespace sy {

namespace {
/// How much of what a program said is kept: an RDP program may talk for as long as the desktop is open.
constexpr int kKeptOutput = 4096, kShownLine = 300;
/// How long "Open" waits after the program was started: a desktop takes a moment to show.
constexpr int kOpenHeldMs = 3000;
/// The most Core takes of a CA file (docs/api.md, "Databases").
constexpr qint64 kMostCa = 512 * 1024;

QString shown(const QJsonValue &v) { return shownText(v.toString()); }

/// " · 14:05" for today, " · 3 May" before; nothing without a time.
QString when(const QJsonValue &time)
{
    const QDateTime at = QDateTime::fromString(time.toString(), Qt::ISODateWithMs).toLocalTime();
    if (!at.isValid()) return {};
    return QStringLiteral(" \u00b7 ") + at.toString(at.date() == QDate::currentDate() ? QStringLiteral("HH:mm") : QStringLiteral("d MMM"));
}

QString keyType(const QString &type)
{
    if (type == QLatin1String("x509")) return QStringLiteral("Certificate");
    if (type == QLatin1String("ssh-ed25519")) return QStringLiteral("ED25519");
    if (type == QLatin1String("ssh-rsa")) return QStringLiteral("RSA");
    if (type.startsWith(QLatin1String("ecdsa-"))) return QStringLiteral("ECDSA");
    return shownText(type);
}

/// The field of the form a refusal of `servers.save` is about (`data.field`), by the form's name for it; empty for none.
QString fieldOf(const QJsonValue &data)
{
    const QString field = data.toObject().value("field").toString();
    if (field == QLatin1String("key_file")) return QStringLiteral("keyFile");
    static const QStringList known{"name", "protocol", "address", "port", "user", "auth", "secret",
                                   "database", "tls", "through", "aws", "limits", "hide"};
    return known.contains(field) ? field : QString();
}

QString lastLine(const QByteArray &output)
{
    const QStringList lines = QString::fromUtf8(output).split('\n', Qt::SkipEmptyParts);
    for (auto it = lines.crbegin(); it != lines.crend(); ++it)
        if (const QString line = shownText(it->simplified()); !line.isEmpty()) return line.left(kShownLine);
    return {};
}

QVariantMap way(const char *id, const char *label) { return {{"id", id}, {"label", label}}; }

/// Core's text of several lines: each shown as it is.
QString shownLines(const QString &text)
{
    QStringList lines = text.split('\n');
    for (QString &line : lines) line = shownText(line);
    return lines.join('\n');
}

/// What only a database has, for its row and its form. Every row has these, empty where there is nothing.
QVariantMap databaseOf(const QJsonObject &s, const QHash<QString, QString> &names)
{
    const QJsonObject tls = s.value("tls").toObject(), ca = tls.value("ca").toObject(), aws = s.value("aws").toObject(),
                      limits = s.value("limits").toObject();
    const int seconds = limits.value("seconds").toInt(30), rows = limits.value("rows").toInt(500);
    const QString through = s.value("through").toString();
    QString second = QStringLiteral("%1 s, %2 rows").arg(seconds).arg(rows);
    if (!through.isEmpty()) second.prepend(QStringLiteral("through ") + names.value(through, shownText(through)) + QStringLiteral(" \u00b7 "));

    QString certificates;
    if (const int count = ca.value("certificates").toInt(); count > 0)
        certificates = shown(ca.value("name")) + QStringLiteral(" \u00b7 %1 ").arg(count) + (count == 1 ? QStringLiteral("certificate") : QStringLiteral("certificates"));
    QStringList hide;
    for (const auto &pattern : s.value("hide").toArray()) hide << pattern.toString();

    return {{"database", s.value("database").toString()},
            {"tlsMode", tls.value("mode").toString()},
            {"ca", certificates},
            {"through", through},
            {"awsProfile", aws.value("profile").toString()},
            {"awsRegion", aws.value("region").toString()},
            {"seconds", limits.value("seconds").toInt()},
            {"rowLimit", limits.value("rows").toInt()},
            {"hide", hide.join(QStringLiteral(", "))},
            {"second", second}};
}
}

ServersController::ServersController(RpcFunction rpc, AgentLookup session, QObject *parent, bool saved)
    : Instrument(std::move(rpc), std::move(session), parent), m_saved(saved), m_rows(this)
{
    if (saved) m_agent = QStringLiteral("saved"), m_shown = true;
}

void ServersController::call(const char *method, QJsonObject params, std::function<void(const RpcResult &)> done)
{
    if (!m_saved) params.insert("session_id", m_agent);
    m_rpc(QLatin1String(m_saved ? "saved_servers." : "servers.") + QLatin1String(method), params, std::move(done));
}

// A desktop that is open stays open when Switchyard is closed: its program is let go, not ended.
ServersController::~ServersController()
{
    for (QProcess *program : std::as_const(m_programs)) {
        program->disconnect(this);
        program->setParent(nullptr);
    }
}

QVariantMap ServersController::view() const
{
    QStringList protocols;
    for (const auto &value : m_answer.value("protocols").toArray()) // what Core can do and this app can fill in
        // An agent cannot work with a desktop, so none is saved.
        if (const QString word = value.toString(); word == QLatin1String("ssh") || (word == QLatin1String("rdp") && !m_saved)) protocols << word;
    QVariantList sshServers;
    bool hasDatabase = !databaseProtocols().isEmpty(); // offered, or one in the list
    for (const auto &value : m_answer.value("servers").toArray()) {
        const QJsonObject s = value.toObject();
        const QString protocol = s.value("protocol").toString();
        hasDatabase = hasDatabase || protocol == QLatin1String("postgres") || protocol == QLatin1String("mongodb");
        if (protocol == QLatin1String("ssh"))
            sshServers << QVariantMap{{"id", s.value("id").toString()}, {"name", shown(s.value("name"))}};
    }
    QVariantMap howto;
    for (const QString &word : databaseProtocols())
        howto.insert(word, shownLines(m_answer.value("database_howto").toObject().value(word).toString()));
    return {{"loaded", m_loaded},
            {"databaseProtocols", databaseProtocols()},
            {"hasDatabase", hasDatabase},
            {"databaseHowto", howto},
            {"sshServers", sshServers},
            {"error", m_error},
            {"computer", shown(m_answer.value("computer"))},
            {"secretStore", shown(m_answer.value("secret_store"))},
            {"usable", m_answer.value("usable").toBool()},
            {"note", shown(m_answer.value("note"))},
            {"protocols", protocols},
            {"updateCommand", shown(m_answer.value("update_command"))},
            {"hasRdpProgram", m_answer.contains("rdp_program") && !m_answer.value("rdp_program").isNull()}};
}

QStringList ServersController::databaseProtocols() const
{
    QStringList protocols;
    if (!m_databases) return protocols;
    for (const auto &value : m_answer.value("database_protocols").toArray())
        if (const QString word = value.toString(); word == QLatin1String("postgres") || word == QLatin1String("mongodb")) protocols << word;
    return protocols;
}

void ServersController::setDatabases(bool on)
{
    if (m_databases == on) return;
    m_databases = on;
    rebuild();
}

bool ServersController::keepsSecret(const QString &id, const QString &protocol, const QString &auth) const
{
    const QJsonObject s = byId(id);
    return s.value("has_secret").toBool() && s.value("protocol").toString() == protocol && s.value("auth").toString() == auth;
}

QVariantList ServersController::signInWays(const QString &kind) const
{
    QVariantList ways{way("password", "Password")};
    if (kind == QLatin1String("postgres")) ways << way("aws_sso", "AWS login (SSO profile)");
    return ways;
}

QVariantList ServersController::certificateWays(const QString &through, const QString &auth) const
{
    QVariantList ways{way("public", "Public authority"), way("ca", "A CA file"), way("pinned", "This certificate only")};
    if (!through.isEmpty() && auth != QLatin1String("aws_sso")) ways << way("none", "None (only through a server)");
    return ways;
}

QVariantMap ServersController::readCa(const QString &path) const
{
    const QFileInfo info(path);
    const QString name = info.fileName();
    const auto unreadable = [&name](const QString &why) {
        return QVariantMap{{"error", shownText(QStringLiteral("Could not read %1: %2").arg(name, why))}};
    };
    // A pipe or a device is not opened at all: opening or reading one may never end.
    if (info.exists() && !info.isFile()) return unreadable(QStringLiteral("it is not a plain file"));
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) return unreadable(file.errorString());
    const QByteArray bytes = file.read(kMostCa + 1);
    if (file.error() != QFileDevice::NoError) return unreadable(file.errorString());
    if (bytes.isEmpty()) return unreadable(QStringLiteral("the file is empty"));
    if (bytes.size() > kMostCa) return {{"error", QStringLiteral("This file is too big for a CA file.")}};
    return {{"name", name}, {"text", QString::fromUtf8(bytes)}};
}

void ServersController::showFor(const QString &agent, bool shown)
{
    if (agent == m_agent && shown == m_shown) return; // `servers_changed` says when to read again
    if (agent != m_agent) {
        m_agent = agent;
        m_answer = {};
        m_error.clear();
        m_loaded = false;
        m_taken = ++m_asked;
        rebuild();
    }
    m_shown = shown;
    reload();
}

void ServersController::serversChanged(const QString &agent)
{
    if (agent == m_agent) reload();
}

void ServersController::reload()
{
    if (!m_shown || !m_supported || m_agent.isEmpty()) return;
    const int asked = ++m_asked;
    call("list", {}, [this, agent = m_agent, asked](const RpcResult &r) {
        if (agent != m_agent || asked <= m_taken) return;
        if (r.ok) return take(agent, asked, r.result.toObject());
        m_error = shownText(r.errorMessage);
        bump();
    });
}

/// An answer that holds the whole list. One that was overtaken is read again instead.
void ServersController::take(const QString &agent, int asked, const QJsonObject &answer)
{
    if (agent != m_agent) return;
    if (asked <= m_taken) return reload();
    m_taken = asked;
    // What was refused was about the server as it was.
    for (const auto &value : answer.value("servers").toArray()) {
        const QJsonObject now = value.toObject();
        const QString key = keyOf(now.value("id").toString()), state = now.value("state").toString();
        if (m_states.contains(key) && m_states.value(key) != state) m_problems.remove(key);
        m_states.insert(key, state);
    }
    m_answer = answer;
    m_error.clear();
    m_loaded = true;
    rebuild();
}

void ServersController::rebuild()
{
    QList<PlanRows::Row> rows;
    const QStringList offeredDatabases = databaseProtocols();
    QHash<QString, QString> names;
    for (const auto &value : m_answer.value("servers").toArray())
        names.insert(value.toObject().value("id").toString(), shown(value.toObject().value("name")));
    for (const auto &value : m_answer.value("servers").toArray()) {
        const QJsonObject s = value.toObject(), key = s.value("host_key").toObject();
        const QString id = s.value("id").toString(), protocol = s.value("protocol").toString(), state = s.value("state").toString();
        const bool rdp = protocol == QLatin1String("rdp"), database = offeredDatabases.contains(protocol);
        const bool known = rdp || database || protocol == QLatin1String("ssh");
        const bool trying = m_trying.contains(keyOf(id));

        QString target = shown(s.value("address"));
        if (const QString user = shown(s.value("user")); !user.isEmpty()) target.prepend(user + '@');
        if (const int port = s.value("port").toInt()) target += QStringLiteral(", port %1").arg(port);
        if (const QString named = database ? shown(s.value("database")) : QString(); !named.isEmpty()) target += QStringLiteral(" / ") + named;

        QString words = shownText(state), tone;
        if (state == QLatin1String("ready")) {
            const bool readsOnly = database && s.value("access").toObject().value("reads_only").toBool();
            words = readsOnly ? QStringLiteral("Reads only") : QStringLiteral("Ready");
            tone = QStringLiteral("good");
            words += when(s.value("worked_at"));
        } else if (state == QLatin1String("new") && s.value("problem").toObject().value("kind").toString() == QLatin1String("reached")) {
            words = QStringLiteral("Answers"); // the server did, the login was not tried
            words += when(s.value("worked_at"));
        } else if (state == QLatin1String("new")) {
            words = QStringLiteral("Not tried yet");
        } else if (state == QLatin1String("needs_you")) {
            words = QStringLiteral("Needs you");
            tone = QStringLiteral("attention");
        } else if (state == QLatin1String("unreachable")) {
            words = QStringLiteral("Not reachable");
            tone = QStringLiteral("attention");
        }
        const bool changed = key.value("state").toString() == QLatin1String("changed");
        if (changed) words = QStringLiteral("Key changed"), tone = QStringLiteral("bad");
        if (trying) words = QStringLiteral("Trying\u2026"), tone.clear();

        const QJsonObject offered = changed || key.value("state").toString() == QLatin1String("offered") ? key.value("offered").toObject() : QJsonObject();
        const QJsonObject accepted = changed ? key.value("accepted").toObject() : QJsonObject();
        const bool certificate = offered.value("key_type").toString() == QLatin1String("x509");
        const QString accept = changed ? (certificate ? QStringLiteral("Accept the new certificate") : QStringLiteral("Accept the new key"))
                                       : (certificate ? QStringLiteral("Accept certificate") : QStringLiteral("Accept key"));

        QVariantMap data{{"id", id},
                                   {"name", shown(s.value("name"))},
                                   {"protocol", protocol},
                                   {"protocolLabel", database ? (protocol == QLatin1String("mongodb") ? QStringLiteral("MongoDB") : QStringLiteral("Postgres"))
                                                     : known ? protocol.toUpper() : shownText(protocol)},
                                   {"isDatabase", database},
                                   {"known", known},
                                   {"rdp", rdp},
                                   {"address", s.value("address").toString()},
                                   {"port", s.value("port").toInt()},
                                   {"user", s.value("user").toString()},
                                   {"auth", s.value("auth").toString()},
                                   {"keyFile", s.value("key_file").toString()},
                                   {"hasSecret", s.value("has_secret").toBool()},
                                   {"target", target},
                                   {"words", words},
                                   {"tone", tone},
                                   {"problem", shown(s.value("problem").toObject().value("text"))},
                                   {"keyChanged", changed},
                                   {"offered", shown(offered.value("fingerprint"))},
                                   {"offeredType", keyType(offered.value("key_type").toString())},
                                   {"accepted", shown(accepted.value("fingerprint"))},
                                   {"acceptedType", keyType(accepted.value("key_type").toString())},
                                   {"accept", accept},
                                   {"trying", trying},
                                   {"busy", m_busy.contains(keyOf(id))},
                                   // Saved in Settings and lent to this agent: it is changed there.
                                   {"lent", s.value("saved").toBool()},
                                   {"opening", m_opening.contains(keyOf(id))},
                                   {"note", m_problems.value(keyOf(id))}};
        data.insert(databaseOf(database ? s : QJsonObject(), names));
        if (!database) data.insert(QStringLiteral("second"), QString());
        rows << PlanRows::Row{id, data};
    }
    m_rows.set(rows);
    bump();
}

QJsonObject ServersController::byId(const QString &id) const
{
    for (const auto &value : m_answer.value("servers").toArray())
        if (value.toObject().value("id").toString() == id) return value.toObject();
    return {};
}

void ServersController::save(int number, const QVariantMap &form, const QString &secret, bool forgetSecret, bool andTry)
{
    const auto typed = [&form](const char *key) { return form.value(QLatin1String(key)).toString().trimmed(); };
    const QString id = typed("id"), name = typed("name"), auth = typed("auth");
    QJsonObject server{{"name", name}, {"protocol", typed("protocol")}, {"address", typed("address")}, {"auth", auth}};
    if (!id.isEmpty()) server.insert("id", id);
    if (!portOf(number, typed("port"), server)) return;
    if (const QString user = typed("user"); !user.isEmpty()) server.insert("user", user);
    const bool takesSecret = auth == QLatin1String("password") || auth == QLatin1String("key_file");
    if (auth == QLatin1String("key_file")) server.insert("key_file", typed("keyFile"));
    QJsonObject params{{"server", server}};
    if (takesSecret && !secret.isEmpty()) params.insert("secret", secret);
    else if (takesSecret && forgetSecret) params.insert("forget_secret", true);
    submit(number, id, name, params, andTry);
}

void ServersController::saveDatabase(int number, const QVariantMap &form, const QString &secret, bool forgetSecret, bool andTry)
{
    const auto typed = [&form](const char *key) { return form.value(QLatin1String(key)).toString().trimmed(); };
    const QString id = typed("id"), name = typed("name"), protocol = typed("protocol"), mode = typed("mode");
    const bool aws = protocol == QLatin1String("postgres") && typed("auth") == QLatin1String("aws_sso");
    QJsonObject server{{"name", name}, {"protocol", protocol}, {"address", typed("address")}, {"auth", aws ? "aws_sso" : "password"}};
    if (!id.isEmpty()) server.insert("id", id);
    if (!portOf(number, typed("port"), server)) return;
    for (const char *key : {"database", "user", "through"})
        if (const QString word = typed(key); !word.isEmpty()) server.insert(QLatin1String(key), word);
    QJsonObject tls{{"mode", mode}};
    // Without a file chosen now, the stored one stays.
    if (const QString text = form.value(QStringLiteral("caText")).toString(); mode == QLatin1String("ca") && !text.isEmpty()) {
        tls.insert("ca", text);
        server.insert("ca_name", form.value(QStringLiteral("caName")).toString());
    }
    server.insert("tls", tls);
    if (aws) server.insert("aws", QJsonObject{{"profile", typed("profile")}, {"region", typed("region")}});
    const QString seconds = typed("seconds"), rows = typed("rows");
    if (!seconds.isEmpty() || !rows.isEmpty()) // empty: what Core takes then; out of its range: Core says so
        server.insert("limits", QJsonObject{{"seconds", seconds.isEmpty() ? 30 : seconds.toInt()}, {"rows", rows.isEmpty() ? 500 : rows.toInt()}});
    QJsonArray hide;
    for (const QString &pattern : typed("hide").split(',', Qt::SkipEmptyParts))
        if (const QString word = pattern.trimmed(); !word.isEmpty()) hide << word;
    if (!hide.isEmpty()) server.insert("hide", hide);
    QJsonObject params{{"server", server}};
    if (!aws && !secret.isEmpty()) params.insert("secret", secret);
    else if (!aws && forgetSecret) params.insert("forget_secret", true);
    submit(number, id, name, params, andTry);
}

/// An empty port is Core's to choose.
bool ServersController::portOf(int number, const QString &typed, QJsonObject &server)
{
    if (typed.isEmpty()) return true;
    bool isNumber = false;
    const int value = typed.toInt(&isNumber);
    if (!isNumber || value < 1 || value > 65535) {
        emit refused(number, QStringLiteral("port"), QStringLiteral("A port is a number from 1 to 65535."));
        return false;
    }
    server.insert("port", value);
    return true;
}

void ServersController::submit(int number, const QString &id, const QString &name, const QJsonObject &params, bool andTry)
{
    // One request for a server at a time: a save holds it too, also after its form was closed.
    const QString key = id.isEmpty() ? QString() : keyOf(id);
    if (!key.isEmpty()) {
        if (m_busy.contains(key)) {
            emit refused(number, QString(), QStringLiteral("Something else is being done with this server. Save again when it is over."));
            return;
        }
        m_busy.insert(key);
        rebuild();
    }

    const int asked = ++m_asked;
    call("save", params, [this, number, agent = m_agent, key, asked, id, name, andTry](const RpcResult &r) {
        m_busy.remove(key);
        if (agent != m_agent) return; // the form it came from is gone
        rebuild();
        if (!r.ok) {
            emit refused(number, fieldOf(r.errorData), shownText(r.errorMessage));
            return;
        }
        m_problems.remove(keyOf(id));
        take(agent, asked, r.result.toObject());
        emit saved(number);
        if (!andTry || !r.result.toObject().value("usable").toBool()) return;
        for (const auto &value : r.result.toObject().value("servers").toArray()) {
            const QJsonObject s = value.toObject();
            // Names of one agent differ in more than their case.
            if (id.isEmpty() ? s.value("name").toString().compare(name, Qt::CaseInsensitive) == 0 : s.value("id").toString() == id)
                return tryServer(s.value("id").toString());
        }
    });
}

void ServersController::tryServer(const QString &id)
{
    const QString key = keyOf(id);
    if (m_agent.isEmpty() || m_busy.contains(key)) return;
    m_busy.insert(key);
    m_trying.insert(key);
    m_problems.remove(key);
    rebuild();
    const int asked = ++m_asked;
    call("try", {{"id", id}}, [this, agent = m_agent, key, asked](const RpcResult &r) {
        m_trying.remove(key);
        m_busy.remove(key);
        if (!r.ok) m_problems.insert(key, shownText(r.errorMessage));
        if (agent != m_agent) return;
        rebuild();
        // A try takes up to a minute: a list read meanwhile may be older than its answer, or newer.
        if (r.ok) take(agent, asked, r.result.toObject());
    });
}

void ServersController::send(const QString &method, const QString &id, QJsonObject params)
{
    const QString key = keyOf(id);
    if (m_busy.contains(key)) return;
    m_busy.insert(key);
    params.insert("id", id);
    m_problems.remove(key);
    rebuild();
    const int asked = ++m_asked;
    call(method.toLatin1().constData(), params, [this, agent = m_agent, key, asked](const RpcResult &r) {
        m_busy.remove(key);
        if (!r.ok) m_problems.insert(key, shownText(r.errorMessage));
        if (agent != m_agent) return;
        if (r.ok) {
            take(agent, asked, r.result.toObject());
            return rebuild(); // also when the answer was overtaken: the buttons are free again
        }
        rebuild();
        reload(); // the list may hold why: another key, a server that is gone
    });
}

void ServersController::acceptKey(const QString &id, const QString &fingerprint)
{
    send(QStringLiteral("accept_key"), id, {{"fingerprint", fingerprint}});
}

void ServersController::remove(const QString &id) { send(QStringLiteral("remove"), id, {}); }

void ServersController::open(const QString &id)
{
    const QString key = keyOf(id);
    if (byId(id).isEmpty() || m_busy.contains(key) || m_opening.contains(key)) return;
    m_busy.insert(key);
    m_opening.insert(key, ++m_openings);
    m_problems.remove(key);
    rebuild();
    m_rpc(QStringLiteral("servers.open"), {{"session_id", m_agent}, {"id", id}}, [this, key](const RpcResult &r) {
        m_busy.remove(key);
        QStringList argv;
        for (const auto &word : r.result.toObject().value("argv").toArray()) argv << word.toString();
        if (!r.ok) m_problems.insert(key, shownText(r.errorMessage));
        if (r.ok && !argv.isEmpty()) run(key, argv);
        else m_opening.remove(key);
        rebuild();
    });
}

/// Starts it here, with its arguments as they are, in a session of its own: it lives on when Switchyard ends. What it
/// says on stderr goes to a file, not to a pipe that would end it then, and is shown only when it fails.
void ServersController::run(const QString &key, const QStringList &argv)
{
    auto *program = new QProcess(this);
    m_programs << program;
    program->setStandardInputFile(QProcess::nullDevice());
    program->setStandardOutputFile(QProcess::nullDevice());
    program->setChildProcessModifier([] { ::setsid(); });
    const auto output = std::make_shared<QTemporaryFile>(QDir::tempPath() + QStringLiteral("/switchyard-open-XXXXXX"));
    program->setStandardErrorFile(output->open() ? output->fileName() : QProcess::nullDevice());
    const auto done = [this, key, program](const QString &problem) {
        m_programs.removeOne(program);
        program->deleteLater();
        if (problem.isEmpty()) return;
        m_opening.remove(key); // it failed: it can be tried again at once
        m_problems.insert(key, problem);
        rebuild();
    };
    connect(program, &QProcess::started, this, [this, key, output] {
        // Both ends are open: the name can go, and nothing stays behind on the disk.
        if (output->isOpen() && QFile::remove(output->fileName())) output->setAutoRemove(false);
        QTimer::singleShot(kOpenHeldMs, this, [this, key, number = m_opening.value(key)] {
            if (m_opening.value(key) != number) return;
            m_opening.remove(key);
            rebuild();
        });
    });
    connect(program, &QProcess::finished, this, [output, done](int code, QProcess::ExitStatus status) {
        if (status == QProcess::NormalExit && code == 0) return done({});
        output->seek(std::max<qint64>(0, output->size() - kKeptOutput));
        const QString line = lastLine(output->read(kKeptOutput));
        done(line.isEmpty() ? QStringLiteral("The program ended with code %1.").arg(code) : line);
    });
    connect(program, &QProcess::errorOccurred, this, [program, done](QProcess::ProcessError error) {
        if (error != QProcess::FailedToStart) return;
        done(shownText(QStringLiteral("Could not run %1: %2").arg(program->program(), program->errorString())));
    });
    program->start(argv.first(), argv.mid(1));
}

} // namespace sy
