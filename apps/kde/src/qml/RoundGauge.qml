import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Switchyard.Native
import org.kde.kirigami as Kirigami

/// A share of a capacity as a ring, with the percentage inside and the name and figure below.
ColumnLayout {
    id: gauge
    property string label
    property string text           // the figure, e.g. "6.8 GB", or "Not available"
    property string percentText    // the share, e.g. "27%"
    property real fraction: -1     // negative: not available
    property real size: Kirigami.Units.gridUnit * 3.6
    spacing: Kirigami.Units.smallSpacing
    Accessible.role: Accessible.Graphic
    Accessible.name: label
    Accessible.description: fraction < 0 ? "Not available" : text + ", " + percentText + " of what the computer can give"
    Item {
        Layout.alignment: Qt.AlignHCenter
        implicitWidth: gauge.size
        implicitHeight: gauge.size
        ArcGauge {
            anchors.fill: parent
            fraction: gauge.fraction
            thickness: Math.max(4, gauge.size / 12)
            trackColor: Qt.rgba(Kirigami.Theme.textColor.r, Kirigami.Theme.textColor.g, Kirigami.Theme.textColor.b, 0.16)
            fillColor: Brand.signalOrange
        }
        QQC2.Label {
            textFormat: Text.PlainText
            anchors.centerIn: parent
            text: gauge.fraction < 0 ? "n/a" : gauge.percentText
            font.weight: Font.DemiBold
            opacity: gauge.fraction < 0 ? 0.6 : 1
        }
    }
    QQC2.Label { textFormat: Text.PlainText; text: gauge.label; Layout.alignment: Qt.AlignHCenter }
    QQC2.Label { textFormat: Text.PlainText; text: gauge.text; Layout.alignment: Qt.AlignHCenter; font: Kirigami.Theme.smallFont; opacity: 0.7 }
}
