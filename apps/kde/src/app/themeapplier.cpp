#include "themeapplier.h"

#include <KColorScheme>
#include <KSharedConfig>
#include <QApplication>
#include <QToolTip>
#include <QDBusPendingReply>
#include <QDBusPendingCallWatcher>
#include <QDBusMessage>
#include <QDir>
#include <QFile>
#include <QSaveFile>
#include <QStandardPaths>
#include <QStyleHints>

namespace {
const QString portalPath = QStringLiteral("/org/freedesktop/portal/desktop");
const QString portalSettings = QStringLiteral("org.freedesktop.portal.Settings");
const QString appearance = QStringLiteral("org.freedesktop.appearance");
const QString colorScheme = QStringLiteral("color-scheme");
}

SystemAppearance::SystemAppearance(const QDBusConnection &bus, QObject *parent) : DesktopAppearance(parent)
{
    const QString service = QStringLiteral("org.freedesktop.portal.Desktop");
    connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, this, &DesktopAppearance::changed);
    QDBusConnection connection = bus;
    connection.connect(service, portalPath, portalSettings, QStringLiteral("SettingChanged"), this,
                       SLOT(settingChanged(QString, QString, QDBusVariant)));
    // Asked without waiting: the portal may have to be started first, and the window must not wait for it.
    auto request = QDBusMessage::createMethodCall(service, portalPath, portalSettings, QStringLiteral("ReadOne"));
    request << appearance << colorScheme;
    auto *watcher = new QDBusPendingCallWatcher(connection.asyncCall(request), this);
    connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, watcher] {
        const QDBusPendingReply<QDBusVariant> reply = *watcher;
        if (reply.isValid()) take(reply.value().variant().toUInt());
        watcher->deleteLater();
    });
}

bool SystemAppearance::isDark() const
{
    if (m_portal != 0) return m_portal == 1;
    return QGuiApplication::styleHints()->colorScheme() == Qt::ColorScheme::Dark;
}

void SystemAppearance::settingChanged(const QString &space, const QString &key, const QDBusVariant &value)
{
    if (space == appearance && key == colorScheme) take(value.variant().toUInt());
}

void SystemAppearance::take(uint portalScheme)
{
    if (portalScheme == m_portal) return;
    m_portal = portalScheme;
    Q_EMIT changed();
}

namespace {
/// KWin reads the scheme of the title bar from the disk, so it gets a copy of the built-in file in our cache.
/// Where that cannot be written, the built-in one still colours everything inside the window.
QString onDisk(const QString &builtIn)
{
    const QString directory = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
    const QString path = directory + QLatin1Char('/') + builtIn.section(QLatin1Char('/'), -1);
    QFile source(builtIn);
    if (directory.isEmpty() || !QDir().mkpath(directory) || !source.open(QIODevice::ReadOnly)) return builtIn;
    QSaveFile copy(path);
    if (!copy.open(QIODevice::WriteOnly)) return builtIn;
    copy.write(source.readAll());
    return copy.commit() ? path : builtIn;
}
}

SwitchyardSchemeApplier::SwitchyardSchemeApplier(DesktopAppearance *desktop, QObject *parent)
    : QObject(parent), m_desktop(desktop)
{
    connect(desktop, &DesktopAppearance::changed, this, [this] { if (m_worn) wear(); });
}

QString SwitchyardSchemeApplier::builtInScheme(bool dark)
{
    return dark ? QStringLiteral(":/colors/SwitchyardDark.colors") : QStringLiteral(":/colors/SwitchyardLight.colors");
}

QString SwitchyardSchemeApplier::apply(const QString &theme)
{
    m_theme = theme;
    wear();
    return {};
}

void SwitchyardSchemeApplier::wear()
{
    const bool dark = m_theme == QLatin1String("dark") || (m_theme != QLatin1String("light") && m_desktop->isDark());
    if (m_worn && dark == m_dark) return;
    m_worn = true;
    m_dark = dark;
    const QString path = onDisk(builtInScheme(dark));
    // The property comes first: KColorScheme, and so Kirigami and Breeze, read the file it names when the palette
    // changes, and Plasma then leaves our palette alone when the desktop's colours change.
    qApp->setProperty("KDE_COLOR_SCHEME_PATH", path);
    const QPalette palette = KColorScheme::createApplicationPalette(KSharedConfig::openConfig(path));
    QApplication::setPalette(palette);
    QToolTip::setPalette(palette); // Plasma gives native tooltips a palette of their own
}
