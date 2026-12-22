// Local re-authentication that guards admin settings (design 8.2): KWallet unlock on KDE.
#pragma once

#include <QObject>
#include <QWindow>
#include <functional>

class AdminAuthenticator : public QObject {
    Q_OBJECT
public:
    using Done = std::function<void(bool ok, const QString &error)>;
    using QObject::QObject;
    /// Ask the user to prove presence. `done` is called exactly once.
    virtual void authenticate(Done done) = 0;
};

/// Opens the user's default KWallet; the wallet's own password prompt is the re-authentication.
class KWalletAuthenticator : public AdminAuthenticator {
    Q_OBJECT
public:
    explicit KWalletAuthenticator(QObject *parent = nullptr);
    void authenticate(Done done) override;
    void setWindowId(WId id) { m_windowId = id; }

private:
    WId m_windowId = 0;
};
