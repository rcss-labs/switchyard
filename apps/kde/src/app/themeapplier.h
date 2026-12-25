// Switchyard wears its own warm colours, never the desktop's colour scheme. The Theme setting (System, Light,
// Dark) picks one of our two KDE colour scheme files; the palette, Kirigami.Theme and the Breeze-drawn controls
// all read it. The Konsole terminal keeps the colours of the user's Konsole profile.
#pragma once

#include <QDBusConnection>
#include <QDBusVariant>
#include <QObject>
#include <QString>

/// Applies one of "system", "light" or "dark". Returns an empty string when it worked, else why it did not.
class ThemeApplier {
public:
    virtual ~ThemeApplier() = default;
    virtual QString apply(const QString &theme) = 0;
};

/// Whether the desktop itself is light or dark, whatever colours the application wears.
class DesktopAppearance : public QObject {
    Q_OBJECT
public:
    using QObject::QObject;
    virtual bool isDark() const = 0;
Q_SIGNALS:
    void changed();
};

/// The desktop's settings portal (org.freedesktop.appearance color-scheme), which KDE and GNOME both serve.
/// Without an answer from it, what the platform theme told Qt, and light when that is nothing either. Qt alone
/// does not do: Plasma's theme stops following the desktop once an application has colours of its own.
class SystemAppearance : public DesktopAppearance {
    Q_OBJECT
public:
    explicit SystemAppearance(const QDBusConnection &bus = QDBusConnection::sessionBus(), QObject *parent = nullptr);
    bool isDark() const override;

private Q_SLOTS:
    void settingChanged(const QString &space, const QString &key, const QDBusVariant &value);

private:
    void take(uint portalScheme);

    uint m_portal = 0; // 0 no preference, 1 dark, 2 light
};

/// System follows the desktop, live; Light and Dark are our two schemes. The user's settings are never written.
class SwitchyardSchemeApplier : public QObject, public ThemeApplier {
    Q_OBJECT
public:
    explicit SwitchyardSchemeApplier(DesktopAppearance *desktop, QObject *parent = nullptr);
    QString apply(const QString &theme) override;
    /// The scheme file built into the program.
    static QString builtInScheme(bool dark);

private:
    void wear();

    DesktopAppearance *m_desktop;
    QString m_theme = QStringLiteral("system");
    bool m_dark = false;
    bool m_worn = false;
};
