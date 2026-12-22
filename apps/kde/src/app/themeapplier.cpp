#include "themeapplier.h"

#include <KColorSchemeManager>
#include <QAbstractItemModel>

QString KColorSchemeApplier::apply(const QString &theme)
{
    auto *manager = KColorSchemeManager::instance();
    // The choice is kept by Switchyard (view-state.ini); the manager must not also write the user's own settings.
    manager->setAutosaveChanges(false);
    QModelIndex index;
    if (theme == QLatin1String("light")) index = manager->indexForSchemeId(QStringLiteral("BreezeLight"));
    else if (theme == QLatin1String("dark")) index = manager->indexForSchemeId(QStringLiteral("BreezeDark"));
    else index = manager->model()->index(0, 0); // the first entry is "Default": follow the desktop
    if (!index.isValid())
        return QStringLiteral("The Breeze %1 colour scheme is not installed on this system.").arg(theme == QLatin1String("dark") ? "Dark" : "Light");
    manager->activateScheme(index);
    return {};
}
