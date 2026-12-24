#include "models/progress.h"

#include <QDateTime>
#include <QJsonArray>

namespace sy {

namespace {
constexpr int kFoldAbove = 12;
}

ProgressController::ProgressController(RpcFunction rpc, World world, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_world(std::move(world))
{
    m_clock.setInterval(30000);
    connect(&m_clock, &QTimer::timeout, this, &ProgressController::ticked);
}

void ProgressController::setSupported(bool on)
{
    m_supported = on;
    if (on) m_clock.start();
    else m_clock.stop();
    if (on && !m_id.isEmpty()) read();
    emit changed();
    emit ticked();
}

double ProgressController::now() const { return double(QDateTime::currentMSecsSinceEpoch()); }

QString ProgressController::elapsed(double since, double now)
{
    if (since <= 0) return {};
    const int minutes = std::max(0, int((now - since) / 60000));
    if (minutes < 1) return QStringLiteral("<1 min");
    return minutes < 60 ? QStringLiteral("%1 min").arg(minutes) : QStringLiteral("%1 h %2 min").arg(minutes / 60).arg(minutes % 60);
}

bool ProgressController::offHint() const { return m_supported && m_world.switchedOff() && m_world.noList(); }

void ProgressController::watch(const QString &id)
{
    if (id != m_id) {
        m_id = id;
        m_lists = {};
        m_unfolded.clear();
        m_taken = m_asked; // answers for the agent before are not taken
        emit cardChanged();
    }
    read();
}

void ProgressController::unwatch(const QString &id)
{
    if (id != m_id) return;
    m_id.clear();
    m_lists = {};
    m_taken = m_asked;
    emit cardChanged();
}

void ProgressController::unfold(const QString &worker)
{
    m_unfolded.insert(worker);
    emit cardChanged();
}

void ProgressController::took(const Session &session)
{
    if (session.id != m_id) return;
    const RunProgress now = session.progress.value_or(RunProgress());
    if (now == m_read) return;
    read();
    emit cardChanged(); // the count of the main list is the session's
}

void ProgressController::read()
{
    if (!m_supported || m_id.isEmpty()) return;
    const auto s = m_world.session(m_id);
    m_read = s && s->progress ? *s->progress : RunProgress();
    const int asked = ++m_asked;
    m_rpc(QString::fromLatin1(method::SessionsProgress), {{"id", m_id}}, [this, asked](const RpcResult &r) {
        // A failed read keeps what was read before.
        if (!r.ok || asked <= m_taken) return;
        m_taken = asked;
        m_lists = r.result.toObject().value("lists").toArray();
        emit cardChanged();
    });
}

QVariantMap ProgressController::card() const
{
    if (m_id.isEmpty()) return {};
    const auto s = m_world.session(m_id);
    const RunProgress run = s && s->progress ? *s->progress : RunProgress();
    const int total = run.total;
    QVariantList lists;
    for (const auto &value : m_lists) {
        const QJsonObject list = value.toObject();
        const QJsonArray all = list.value("steps").toArray();
        if (all.isEmpty()) continue;
        const QString worker = list.value("worker").toString(), role = list.value("role").toString();
        int done = 0;
        for (const auto &step : all) done += step.toObject().value("state").toString() == "done";
        const bool fold = all.size() > kFoldAbove && done > 0 && !m_unfolded.contains(worker);
        QVariantList steps;
        for (const auto &step : all) {
            const QJsonObject o = step.toObject();
            if (fold && o.value("state").toString() == "done") continue;
            steps << o.toVariantMap();
        }
        const bool main = worker == "main";
        lists << QVariantMap{{"worker", worker}, {"heading", main ? QString() : role.isEmpty() ? QStringLiteral("Subagent") : role},
                             {"steps", steps}, {"folded", fold ? done : 0}, {"more", main ? std::max(0, total - int(all.size())) : 0}};
    }
    return {{"id", m_id}, {"line", run.current.isEmpty() ? run.activity : run.current}, {"done", run.hasList ? run.done : 0},
            {"total", run.hasList ? total : 0}, {"since", run.workingSince.isValid() ? double(run.workingSince.toMSecsSinceEpoch()) : 0.0},
            {"lists", lists}};
}

} // namespace sy
