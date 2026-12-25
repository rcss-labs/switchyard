import QtQuick
import QtQuick.Layouts

/// A name and its value on one line.
RowLayout {
    property string name
    property string value
    Layout.fillWidth: true
    spacing: Look.m
    Accessible.role: Accessible.StaticText
    Accessible.name: name + ": " + value
    Words { text: parent.name; quiet: true; Layout.fillWidth: true }
    Words { text: parent.value; opacity: value === "Not available" ? 0.6 : 1; horizontalAlignment: Text.AlignRight }
}
