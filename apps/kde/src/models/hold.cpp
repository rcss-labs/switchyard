#include "hold.h"

namespace sy {

HoldState HoldState::fromJson(const QJsonObject &o)
{
    HoldState s;
    s.on = o.value("on").toBool();
    s.reason = o.value("reason").toString();
    s.until = QDateTime::fromString(o.value("until").toString(), Qt::ISODate);
    s.held = o.value("held").toInt();
    return s;
}

Hold::Hold(Call call, QObject *parent) : QObject(parent), m_call(std::move(call)) {}

void Hold::setSupported(bool supported)
{
    const bool was = m_supported;
    m_supported = supported;
    if (!supported) {
        m_state = {};
        m_asking = m_again = false;
    }
    if (was != supported) Q_EMIT changed();
    if (supported) refresh();
}

// One question at a time: what changed while it was on its way is asked once more.
void Hold::refresh()
{
    if (!m_supported) return;
    if (m_asking) {
        m_again = true;
        return;
    }
    m_asking = true;
    m_call(QStringLiteral("hold.get"), {}, [this](const RpcResult &r) {
        m_asking = false;
        if (r.ok && m_supported) set(HoldState::fromJson(r.result.toObject()));
        if (std::exchange(m_again, false)) refresh();
    });
}

void Hold::start(int minutes)
{
    m_call(QStringLiteral("hold.start"), {{"minutes", minutes}}, [this](const RpcResult &r) { take(r); });
}

void Hold::release()
{
    m_call(QStringLiteral("hold.release"), {}, [this](const RpcResult &r) { take(r); });
}

void Hold::take(const RpcResult &result)
{
    if (!result.ok) Q_EMIT failed(result.errorMessage);
    else if (m_supported) set(HoldState::fromJson(result.result.toObject()));
}

void Hold::set(const HoldState &state)
{
    if (state == m_state) return;
    m_state = state;
    Q_EMIT changed();
}

} // namespace sy
