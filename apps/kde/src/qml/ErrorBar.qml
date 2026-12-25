import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Failures that no page shows by itself. It takes room above the page: the terminal is a widget that would cover
/// anything drawn over it. It stays until it is closed; later ones wait their turn.
ColumnLayout {
    id: bar
    property var waiting: []
    readonly property string first: waiting.length > 0 ? waiting[0] : ""
    visible: waiting.length > 0
    height: visible ? implicitHeight : 0
    // Said by itself too: an alert that changes its words is not announced again.
    onFirstChanged: if (first !== "") message.Accessible.announce(first, Accessible.Assertive)

    Connections {
        target: app
        function onErrorMessage(text) {
            const said = text.length > 600 ? text.slice(0, 600) + "\u2026" : text // a longer one would push the page away
            if (said !== "" && !Brand.saidByThePage(said) && bar.waiting.indexOf(said) < 0) bar.waiting = bar.waiting.concat([said])
        }
    }

    ClosableMessage {
        id: message
        objectName: "errorBar"
        Layout.fillWidth: true
        visible: true
        type: Kirigami.MessageType.Error
        text: app.plainText(bar.first) + (bar.waiting.length > 1 ? "\n(" + (bar.waiting.length - 1) + " more)" : "")
        Accessible.role: Accessible.AlertMessage
        Accessible.name: text
        onDismissed: bar.waiting = bar.waiting.slice(1)
    }
}
