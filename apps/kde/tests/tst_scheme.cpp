// The application's own colours: readable, worn by the palette and Kirigami whatever the desktop wears, and
// following the desktop between light and dark without writing anything of the user's.
#include <KColorScheme>
#include <KSharedConfig>
#include <QApplication>
#include <QToolTip>
#include <QSignalSpy>
#include <QProcess>
#include <QDBusVariant>
#include <QDBusMessage>
#include <QDBusConnection>
#include <QFile>
#include <QPalette>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QTemporaryDir>
#include <QtTest>
#include <cmath>

#include "app/themeapplier.h"

namespace {
struct FakeDesktop : DesktopAppearance {
    bool dark = false;
    bool isDark() const override { return dark; }
    void turn(bool toDark) { dark = toDark; Q_EMIT changed(); }
};

double luminance(const QColor &c)
{
    const auto channel = [](double v) { return v <= 0.04045 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
    return 0.2126 * channel(c.redF()) + 0.7152 * channel(c.greenF()) + 0.0722 * channel(c.blueF());
}
double contrast(const QColor &a, const QColor &b)
{
    const double x = luminance(a), y = luminance(b);
    return (qMax(x, y) + 0.05) / (qMin(x, y) + 0.05);
}
QByteArray read(const QString &path)
{
    QFile file(path);
    return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
}
QString globalsFile() { return qEnvironmentVariable("XDG_CONFIG_HOME") + "/kdeglobals"; }
QColor window() { return QApplication::palette().color(QPalette::Active, QPalette::Window); }
}

/// The desktop's settings portal, as far as light or dark goes, on a bus of the test's own.
class FakePortal : public QObject {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.portal.Settings")
public:
    uint scheme = 0; // 0 no preference, 1 dark, 2 light
public Q_SLOTS:
    QDBusVariant ReadOne(const QString &space, const QString &key)
    {
        return QDBusVariant(space == "org.freedesktop.appearance" && key == "color-scheme" ? scheme : 0u);
    }
};

class TstScheme : public QObject {
    Q_OBJECT
private slots:
    void everyTextColourIsReadableOnItsBackgrounds_data()
    {
        QTest::addColumn<bool>("dark");
        QTest::newRow("light") << false;
        QTest::newRow("dark") << true;
    }
    void everyTextColourIsReadableOnItsBackgrounds()
    {
        QFETCH(bool, dark);
        const auto config = KSharedConfig::openConfig(SwitchyardSchemeApplier::builtInScheme(dark), KConfig::SimpleConfig);
        const KColorScheme::ColorSet sets[] = {KColorScheme::View, KColorScheme::Window, KColorScheme::Button,
                                               KColorScheme::Selection, KColorScheme::Tooltip, KColorScheme::Complementary, KColorScheme::Header};
        for (const auto set : sets) {
            QVERIFY2(KColorScheme::isColorSetSupported(config, set), qPrintable(QString::number(set)));
            for (const auto group : {QPalette::Active, QPalette::Inactive}) {
                const KColorScheme scheme(group, set, config);
                for (const auto back : {KColorScheme::NormalBackground, KColorScheme::AlternateBackground}) {
                    for (int role = KColorScheme::NormalText; role < KColorScheme::NForegroundRoles; ++role) {
                        const QColor ink = scheme.foreground(KColorScheme::ForegroundRole(role)).color();
                        const QColor paper = scheme.background(back).color();
                        QVERIFY2(contrast(ink, paper) >= 4.5, qPrintable(QString("set %1 group %2 role %3: %4 on %5 is %6")
                                     .arg(set).arg(group).arg(role).arg(ink.name(), paper.name()).arg(contrast(ink, paper), 0, 'f', 2)));
                    }
                }
            }
        }
    }

    void thePaletteIsOursAndTheUsersSettingsAreUntouched()
    {
        const QByteArray before = read(globalsFile());
        FakeDesktop desktop;
        SwitchyardSchemeApplier applier(&desktop);
        QCOMPARE(applier.apply("light"), QString());
        QPalette p = QApplication::palette();
        QCOMPARE(p.color(QPalette::Active, QPalette::Window), QColor("#FFFFFF"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Base), QColor("#FFFFFF"));
        QCOMPARE(p.color(QPalette::Active, QPalette::AlternateBase), QColor("#F5F4F0"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Button), QColor("#FFFFFF"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Text), QColor("#1C1C1A"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Highlight), QColor("#E2DFD7"));
        QCOMPARE(p.color(QPalette::Active, QPalette::HighlightedText), QColor("#1C1C1A"));
        QCOMPARE(p.color(QPalette::Inactive, QPalette::Window), QColor("#FFFFFF"));
        QCOMPARE(p.color(QPalette::Inactive, QPalette::Highlight), QColor("#E2DFD7"));
        QCOMPARE(applier.apply("dark"), QString());
        p = QApplication::palette();
        QCOMPARE(p.color(QPalette::Active, QPalette::Window), QColor("#1D1D1C"));
        QCOMPARE(p.color(QPalette::Active, QPalette::AlternateBase), QColor("#161615"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Button), QColor("#262625"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Text), QColor("#F3F2EF"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Highlight), QColor("#383734"));
        QCOMPARE(p.color(QPalette::Active, QPalette::Link), QColor("#6FB1FF"));
        // What Breeze and KWin's title bar read: a real file with our colours, not one of the desktop's.
        const QString path = qApp->property("KDE_COLOR_SCHEME_PATH").toString();
        QVERIFY2(!path.startsWith(':') && QFile::exists(path), qPrintable(path));
        QCOMPARE(read(path), read(SwitchyardSchemeApplier::builtInScheme(true)));
        QCOMPARE(KColorScheme(QPalette::Active, KColorScheme::Header).background().color(), QColor("#161615"));
        QCOMPARE(KColorScheme(QPalette::Active, KColorScheme::View).decoration(KColorScheme::HoverColor).color(), QColor("#F57400"));
        QCOMPARE(QToolTip::palette().color(QPalette::ToolTipBase), QColor("#262625")); // the native ones beside the terminal
        QCOMPARE(QToolTip::palette().color(QPalette::ToolTipText), QColor("#F3F2EF"));
        QCOMPARE(read(globalsFile()), before);
    }

    void systemFollowsTheDesktopAsItChanges()
    {
        FakeDesktop desktop;
        desktop.dark = true;
        SwitchyardSchemeApplier applier(&desktop);
        applier.apply("system");
        QCOMPARE(window(), QColor("#1D1D1C"));
        desktop.turn(false);
        QCOMPARE(window(), QColor("#FFFFFF"));
        desktop.turn(true);
        QCOMPARE(window(), QColor("#1D1D1C"));
        applier.apply("light"); // a chosen theme stays, whatever the desktop does
        desktop.turn(true);
        QCOMPARE(window(), QColor("#FFFFFF"));
        applier.apply("dark");
        desktop.turn(false);
        QCOMPARE(window(), QColor("#1D1D1C"));
        applier.apply("system");
        QCOMPARE(window(), QColor("#FFFFFF"));
    }

    // Plasma's platform theme stops telling Qt about the desktop once an application has colours of its own, so
    // the desktop is asked itself, through the settings portal.
    void theDesktopsSettingsPortalSaysLightOrDarkAndWhenItChanges()
    {
        QProcess daemon;
        daemon.start("dbus-daemon", {"--session", "--print-address", "--nofork"});
        QVERIFY(daemon.waitForReadyRead(5000));
        const QString address = QString::fromLatin1(daemon.readLine()).trimmed();
        {
            QDBusConnection desktopSide = QDBusConnection::connectToBus(address, "portal");
            FakePortal portal;
            portal.scheme = 1;
            QVERIFY(desktopSide.registerObject("/org/freedesktop/portal/desktop", &portal, QDBusConnection::ExportAllSlots));
            QVERIFY(desktopSide.registerService("org.freedesktop.portal.Desktop"));
            SystemAppearance desktop(QDBusConnection::connectToBus(address, "app"));
            QSignalSpy changed(&desktop, &DesktopAppearance::changed);
            QTRY_VERIFY(desktop.isDark());
            QCOMPARE(changed.count(), 1);
            const auto say = [&](uint scheme, const QString &key = "color-scheme") {
                auto signal = QDBusMessage::createSignal("/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings", "SettingChanged");
                signal << "org.freedesktop.appearance" << key << QVariant::fromValue(QDBusVariant(scheme));
                desktopSide.send(signal);
            };
            say(2);
            QTRY_VERIFY(!desktop.isDark());
            say(1, "contrast"); // another setting of the same desktop says nothing about light or dark
            say(1);
            QTRY_VERIFY(desktop.isDark());
            QCOMPARE(changed.count(), 3);
            say(0); // no preference: what Qt knows, which here is nothing, so light
            QTRY_VERIFY(!desktop.isDark());
        }
        QDBusConnection::disconnectFromBus("app");
        QDBusConnection::disconnectFromBus("portal");
        daemon.kill();
        daemon.waitForFinished();
    }

    void withoutAPortalADesktopThatSaysNothingIsLight()
    {
        SystemAppearance desktop(QDBusConnection("nowhere"));
        QVERIFY(!desktop.isDark());
    }

    void kirigamiFollowsInEveryColourSet()
    {
        FakeDesktop desktop;
        SwitchyardSchemeApplier applier(&desktop);
        applier.apply("light");
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData("import QtQuick\nimport org.kde.kirigami as Kirigami\nWindow {\n  visible: true\n  property alias probe: probe\n  Item {\n  id: probe\n"
                          "  property int set\n  Kirigami.Theme.inherit: false\n  Kirigami.Theme.colorSet: set\n"
                          "  property color back: Kirigami.Theme.backgroundColor\n  property color ink: Kirigami.Theme.textColor\n"
                          "  property color highlight: Kirigami.Theme.highlightColor\n}\n}\n", QUrl());
        std::unique_ptr<QObject> window(component.create());
        QVERIFY2(window, qPrintable(component.errorString()));
        QObject *item = window->property("probe").value<QObject *>();
        // Kirigami's colour sets in its own order: View, Window, Button, Selection, Tooltip, Complementary, Header.
        const char *light[] = {"#ffffff", "#ffffff", "#ffffff", "#e2dfd7", "#262625", "#161615", "#f5f4f0"};
        const char *dark[] = {"#1d1d1c", "#1d1d1c", "#262625", "#383734", "#262625", "#161615", "#161615"};
        for (const bool toDark : {false, true, false}) {
            applier.apply(toDark ? "dark" : "light");
            for (int set = 0; set < 7; ++set) {
                item->setProperty("set", set);
                QTRY_COMPARE(item->property("back").value<QColor>().name(), QString(toDark ? dark[set] : light[set]));
                QVERIFY(contrast(item->property("ink").value<QColor>(), item->property("back").value<QColor>()) >= 4.5);
                QCOMPARE(item->property("highlight").value<QColor>().name(), QString(toDark ? "#383734" : "#e2dfd7"));
            }
        }
    }
};

int main(int argc, char **argv)
{
    // A desktop dressed in other colours, which must not show through.
    QTemporaryDir config;
    qputenv("XDG_CONFIG_HOME", config.path().toUtf8());
    qputenv("XDG_CACHE_HOME", config.filePath("cache").toUtf8());
    {
        QFile out(globalsFile());
        if (!out.open(QIODevice::WriteOnly)) return 1;
        for (const char *set : {"View", "View][Inactive", "Window", "Window][Inactive", "Button", "Selection", "Header", "Tooltip", "Complementary"})
            out.write(QByteArray("[Colors:") + set + "]\nBackgroundNormal=255,0,255\nBackgroundAlternate=255,0,255\nForegroundNormal=0,255,0\n");
    }
    QApplication app(argc, argv);
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    TstScheme test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_scheme.moc"
