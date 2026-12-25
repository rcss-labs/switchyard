import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// A message the owner closes. Kirigami's own close button assigns "visible", which breaks the binding: the next message
/// would never show. This one only says that it was closed; the owner clears what it shows.
/// The button is a child and not an action: Kirigami's actions beside a long text make a binding loop.
Kirigami.InlineMessage {
    id: message
    signal dismissed()
    showCloseButton: false
    rightPadding: close.width + Kirigami.Units.smallSpacing * 2
    QQC2.ToolButton {
        id: close
        anchors { right: parent.right; rightMargin: Kirigami.Units.smallSpacing; verticalCenter: parent.verticalCenter }
        text: "Close"
        display: QQC2.AbstractButton.IconOnly
        icon.name: "dialog-close"
        onClicked: message.dismissed()
    }
}
