#include "adminauth.h"

#include <KWallet>
#include <QPointer>

KWalletAuthenticator::KWalletAuthenticator(QObject *parent) : AdminAuthenticator(parent) {}

void KWalletAuthenticator::authenticate(Done done)
{
    if (!KWallet::Wallet::isEnabled()) {
        done(false, QStringLiteral("KWallet is not available, so admin settings cannot be unlocked"));
        return;
    }
    auto *wallet = KWallet::Wallet::openWallet(KWallet::Wallet::LocalWallet(), m_windowId, KWallet::Wallet::Asynchronous);
    if (!wallet) {
        done(false, QStringLiteral("Could not open KWallet"));
        return;
    }
    QObject::connect(wallet, &KWallet::Wallet::walletOpened, this, [wallet, done](bool opened) {
        wallet->deleteLater(); // we only need the unlock prompt, not the wallet's contents
        done(opened, opened ? QString() : QStringLiteral("KWallet was not unlocked"));
    });
}
