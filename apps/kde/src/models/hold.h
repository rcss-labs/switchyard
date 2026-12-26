// The hold on notifications (docs/api.md "The hold"): what Core says of it, and the two things the owner can do.
#pragma once

#include <QDateTime>
#include <QJsonObject>
#include <QObject>
#include <functional>

#include "client/coreclient.h"

namespace sy {

struct HoldState {
    bool on = false;
    QString reason; // meeting, manual
    QDateTime until;
    int held = 0;
    static HoldState fromJson(const QJsonObject &o);
    bool operator==(const HoldState &) const = default;
};

class Hold : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool on READ on NOTIFY changed)
    Q_PROPERTY(int held READ held NOTIFY changed)
public:
    using Call = std::function<void(const QString &method, const QJsonObject &params, std::function<void(const RpcResult &)> done)>;
    explicit Hold(Call call, QObject *parent = nullptr);

    /// The capability `hold`; asks anew each time it is there.
    void setSupported(bool supported);
    void refresh();
    Q_INVOKABLE void start(int minutes);
    Q_INVOKABLE void release();

    bool supported() const { return m_supported; }
    bool on() const { return m_state.on; }
    int held() const { return m_state.held; }
    const HoldState &state() const { return m_state; }

signals:
    void changed();
    void failed(const QString &message);

private:
    void take(const RpcResult &result);
    void set(const HoldState &state);
    Call m_call;
    HoldState m_state;
    bool m_supported = false, m_asking = false, m_again = false;
};

} // namespace sy
