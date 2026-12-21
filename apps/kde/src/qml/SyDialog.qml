import QtQuick
import org.kde.kirigami as Kirigami

/// Dialog that tells the app it is open, so the terminal widget (which sits above the QML scene) can hide.
Kirigami.Dialog {
    id: dialog
    standardButtons: Kirigami.Dialog.NoButton
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 34
    onOpened: Brand.overlayCount++
    onClosed: Brand.overlayCount = Math.max(0, Brand.overlayCount - 1)
}
