// Telemetry to the owner's collector (docs/api.md, "Telemetry"): what the page "Telemetry" asks of Core and the words it
// shows. Core is asked for its status only while the page is shown. Every text from Core is shown as plain text.
#pragma once

#include <QTimer>

#include "models/instruments.h"

namespace sy {

class TelemetryController : public Instrument {
    Q_OBJECT
    /// `error`, `state`, `line`, `problem`, `withoutNames`, `claude` and `codex` ({says, leaves}), `others`
    /// ([{agent, says, leaves}]), `testing`, `answer`.
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
    /// `building`, `body` as it came (only its start when it is very long: `cut`), `path`, `error`.
    Q_PROPERTY(QVariantMap preview READ preview NOTIFY previewChanged)
    /// How often the status is asked for while the page is shown.
    Q_PROPERTY(int interval READ interval WRITE setInterval)
public:
    TelemetryController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);

    QVariantMap view() const;
    QVariantMap preview() const;
    int interval() const { return m_timer.interval(); }
    void setInterval(int ms) { m_timer.setInterval(ms); }

    Q_INVOKABLE void setShown(bool shown);
    /// For a save: reads the stored settings again (`stored`, then `read`), as another app may have changed them.
    Q_INVOKABLE void readSettings();
    /// `settings.save` with `telemetry` alone; answered by `answered`.
    Q_INVOKABLE void save(const QVariantMap &telemetry);
    Q_INVOKABLE void test();
    Q_INVOKABLE void showPreview();
    Q_INVOKABLE void copyPreview() const;
    void reload() override;

signals:
    void previewChanged();
    /// The settings as Core stored them.
    void stored(const QJsonObject &settings);
    void read(bool ok, const QString &message);
    /// How a save went. `refused`: Core did not take what was sent.
    void answered(bool ok, const QString &message, bool refused);

private:
    void fetchSettings(std::function<void(const RpcResult &)> then = {});

    QTimer m_timer;
    bool m_shown = false, m_testing = false, m_building = false;
    int m_asked = 0, m_tested = 0, m_previewed = 0;
    QString m_error, m_answer, m_body, m_path, m_previewError;
    QJsonObject m_status;
};

} // namespace sy
