// The Theme setting (System, Light, Dark) is applied through KDE's own colour scheme manager, the way KDE
// applications offer it: the whole application, Kirigami and the Konsole terminal frame follow the chosen scheme.
#pragma once

#include <QString>

/// Applies one of "system", "light" or "dark". Returns an empty string when it worked, else why it did not.
class ThemeApplier {
public:
    virtual ~ThemeApplier() = default;
    virtual QString apply(const QString &theme) = 0;
};

/// System follows the desktop's colour scheme; Light and Dark are Breeze Light and Breeze Dark.
class KColorSchemeApplier : public ThemeApplier {
public:
    QString apply(const QString &theme) override;
};
