#include <KAboutData>
#include <QApplication>
#include <QCommandLineParser>
#include <QDBusConnection>
#include <QIcon>
#include <QQuickStyle>
#include <QQmlEngine>

#include "appcontroller.h"
#include "themeapplier.h"
#include "mainwindow.h"
#include "place.h"
#include "singleinstance.h"
#include "client/coreclient.h"
#include "viewstate.h"
#include "terminalslot.h"

int main(int argc, char **argv)
{
    // Read first: the window system takes it away when it uses it, and a second start has to pass it on.
    const QString activationToken = qEnvironmentVariable("XDG_ACTIVATION_TOKEN");
    // Taken out before anything is started: no agent's terminal may inherit them.
    const PlaceAsked asked = takePlaceFromEnvironment();
    QApplication app(argc, argv);
    QApplication::setOrganizationName(QStringLiteral("RCSS Labs"));
    QApplication::setApplicationName(QStringLiteral("switchyard"));
    QApplication::setApplicationDisplayName(QStringLiteral("Switchyard"));
    QApplication::setDesktopFileName(QStringLiteral("com.rcsslabs.switchyard"));
    QApplication::setApplicationVersion(QStringLiteral(SWITCHYARD_VERSION));
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));

    KAboutData about(QStringLiteral("switchyard"), QStringLiteral("Switchyard"), QStringLiteral(SWITCHYARD_VERSION),
                     QStringLiteral("Native desktop for working with AI coding agents"), KAboutLicense::MIT);
    about.setDesktopFileName(QStringLiteral("com.rcsslabs.switchyard"));
    KAboutData::setApplicationData(about);

    QCommandLineParser parser;
    parser.setApplicationDescription(about.shortDescription());
    parser.addHelpOption();
    parser.addVersionOption();
    QCommandLineOption socketOption({QStringLiteral("s"), QStringLiteral("socket")}, QStringLiteral("Core socket path (default: $SWITCHYARD_SOCKET or $XDG_RUNTIME_DIR/switchyard.sock)"), QStringLiteral("path"));
    parser.addOption(socketOption);
    parser.process(app);

    // Before anything is read or written: a second copy would have its own tray icon and overwrite the saved view.
    const QString socket = parser.value(socketOption);
    SingleInstance instance(QDBusConnection::sessionBus(), socket.isEmpty() ? sy::CoreClient::defaultSocketPath() : socket);
    if (!instance.start(activationToken, asked.place, asked.text)) return 0;

    // Plasma sets the icon theme. Elsewhere (a plain GNOME or minimal session) fall back to Breeze, which ships
    // with this package's dependencies, so icons never silently disappear.
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
    registerSwitchyardQmlTypes();

    AppController controller;
    // Fixed now, before any update replaces the files: afterwards Linux reports this path as "... (deleted)".
    controller.setExecutablePath(QCoreApplication::applicationFilePath());
    controller.setAppVersion(QStringLiteral(SWITCHYARD_VERSION));
    ViewState viewState(ViewState::defaultPath());
    SystemAppearance desktop;
    SwitchyardSchemeApplier themeApplier(&desktop);
    controller.setThemeApplier(&themeApplier); // before the saved view state, which carries the Theme setting
    controller.setViewState(&viewState);
    MainWindow window(&controller);
    window.setInstance(&instance);
    window.show();
    if (!asked.place.isEmpty()) window.openPlace(parsePlace(asked.place), cleanText(asked.text)); // once Core has answered
    controller.connectToCore(socket);
    return app.exec();
}
