import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// Dialog that tells the app it is open, so the terminal widget (which sits above the QML scene) can hide.
Kirigami.Dialog {
    id: dialog
    // A click beside the dialog would throw away what was typed; Escape and the close button say it on purpose.
    closePolicy: QQC2.Popup.CloseOnEscape
    standardButtons: Kirigami.Dialog.NoButton
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 34
    // Kirigami slides a dialog in from 2 grid units lower than where it ends up. A dialog as tall as the window runs out
    // of the window while it does, Qt then moves it by itself, and "y" is bound to a height that moves with it (binding loop).
    // So it never gets taller than the window minus that slide and the same space above.
    maximumHeight: absoluteMaximumHeight - Kirigami.Units.gridUnit * 4
    onOpened: Brand.overlayCount++
    onClosed: Brand.overlayCount = Math.max(0, Brand.overlayCount - 1)
}
