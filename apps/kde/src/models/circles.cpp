#include "models/circles.h"

#include <QDateTime>
#include <QJsonArray>
#include <QJsonObject>
#include <QLocale>

namespace sy {

namespace {
bool circling(const Session &s)
{
    return s.circles && !s.circlesQuiet && s.state != SessionState::Done && s.state != SessionState::Failed;
}

QString ordinal(int n)
{
    static const QStringList words{"first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"};
    if (n >= 1 && n <= words.size()) return words.at(n - 1);
    const QString tail = n % 100 / 10 == 1 ? QStringLiteral("th")
        : n % 10 == 1 ? QStringLiteral("st") : n % 10 == 2 ? QStringLiteral("nd") : n % 10 == 3 ? QStringLiteral("rd") : QStringLiteral("th");
    return QString::number(n) + tail;
}
}

CirclesController::CirclesController(RpcFunction rpc, SessionLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session))
{
    m_clock.setInterval(30000);
    connect(&m_clock, &QTimer::timeout, this, &CirclesController::changed);
}

void CirclesController::setSupported(bool on)
{
    m_supported = on;
    if (on) m_clock.start();
    else m_clock.stop();
    ++m_revision;
    emit changed();
    if (on && !m_watched.isEmpty()) read();
}

double CirclesController::now() const { return double(QDateTime::currentMSecsSinceEpoch()); }

QVariantMap CirclesController::bar(const QString &id, double now) const
{
    const auto s = m_session(id);
    if (!m_supported || !s || !circling(*s)) return {};
    const Circles &c = *s->circles;
    const int minutes = std::max(1, int((now - double(c.since.toMSecsSinceEpoch())) / 60000));
    const QString lasted = minutes < 60 ? QStringLiteral("%1 min").arg(minutes) : QStringLiteral("%1 h %2 min").arg(minutes / 60).arg(minutes % 60);
    QString sentence;
    if (c.kind == "same_error") {
        sentence = QStringLiteral("The same command failed %1 times with the same error.").arg(c.tries);
        if (c.changedAfterTry > 0) sentence += QStringLiteral(" Nothing in the code changed since the %1 try.").arg(ordinal(c.changedAfterTry));
    } else if (c.kind == "no_change") {
        const QString steps = c.calls > 0 ? QStringLiteral(" and %1 steps").arg(c.calls) : QString();
        sentence = QStringLiteral("It has worked for %1 minutes%2, and no file changed.").arg(minutes).arg(steps);
    }
    return {{"headline", "This agent seems to go in circles for " + lasted}, {"sentence", sentence}, {"sample", c.sample}, {"kind", c.kind}};
}

bool CirclesController::quiet(const QString &id) const
{
    const auto s = m_session(id);
    return m_supported && s && s->circlesQuiet && s->state != SessionState::Done && s->state != SessionState::Failed;
}

void CirclesController::setQuiet(const QString &id, bool quiet)
{
    if (!m_supported) return;
    m_rpc(QString::fromLatin1(method::SessionsCirclesQuiet), {{"id", id}, {"quiet", quiet}}, [this](const RpcResult &r) {
        if (!r.ok) emit failed(r.errorMessage);
    });
}

void CirclesController::watchTries(const QString &id)
{
    m_watched = id;
    m_tries.clear();
    m_problem.clear();
    m_taken = m_asked;
    emit triesChanged();
    read();
}

void CirclesController::unwatchTries()
{
    m_watched.clear();
    m_taken = m_asked;
}

void CirclesController::read()
{
    if (!m_supported || m_watched.isEmpty()) return;
    const auto s = m_session(m_watched);
    m_read = s ? s->circles : std::nullopt;
    const int asked = ++m_asked;
    m_rpc(QString::fromLatin1(method::SessionsCircles), {{"id", m_watched}}, [this, asked](const RpcResult &r) {
        if (asked <= m_taken) return;
        m_taken = asked;
        m_problem = r.ok ? QString() : r.errorMessage;
        if (r.ok) {
            m_tries.clear();
            for (const auto &value : r.result.toObject().value("tries").toArray()) {
                const QJsonObject o = value.toObject();
                const QDateTime at = QDateTime::fromString(o.value("at").toString(), Qt::ISODateWithMs);
                const QJsonValue before = o.value("changed_before");
                m_tries << QVariantMap{{"at", at.toLocalTime().toString(QStringLiteral("HH:mm"))}, {"command", o.value("command").toString()},
                                       {"error", o.value("error").toString()},
                                       {"changed", !before.isBool() ? QString() : before.toBool() ? QStringLiteral("files changed before this try")
                                                                                                  : QStringLiteral("no file changed before this try")}};
            }
        }
        emit triesChanged();
    });
}

void CirclesController::took(const Session &session)
{
    if (session.id == m_watched && session.circles && session.circles != m_read) read();
    const bool now = circling(session);
    const bool was = m_circling.contains(session.id);
    if (now) m_circling.insert(session.id);
    else m_circling.remove(session.id);
    // Only what concerns circles redraws anything: agents report often.
    if (now || was || session.circlesQuiet) {
        ++m_revision;
        emit changed();
    }
    if (was && !session.circles) emit ended(session.id);
}

void CirclesController::removed(const QString &id)
{
    if (m_circling.remove(id)) emit ended(id);
}

} // namespace sy
