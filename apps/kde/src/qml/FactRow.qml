import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// A name and its value on one line.
RowLayout {
    property string name
    property string value
    Layout.fillWidth: true
    spacing: Kirigami.Units.largeSpacing
    Accessible.role: Accessible.StaticText
    Accessible.name: name + ": " + value
    QQC2.Label { textFormat: Text.PlainText; text: parent.name; Layout.fillWidth: true; elide: Text.ElideRight }
    QQC2.Label { textFormat: Text.PlainText; text: parent.value; opacity: value === "Not available" ? 0.6 : 1; horizontalAlignment: Text.AlignRight }
}
