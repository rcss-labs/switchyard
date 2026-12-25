import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2

/// The scrolling body of a page: a centred column with room on every side.
Flickable {
    id: f
    property int maxWidth: 760
    default property alias content: col.data
    contentHeight: col.implicitHeight + Look.xl * 2
    clip: true; boundsBehavior: Flickable.StopAtBounds
    QQC2.ScrollBar.vertical: ThinBar {}
    ColumnLayout {
        id: col
        y: Look.xl
        width: Math.min(f.maxWidth, f.width - Look.xl * 2)
        x: (f.width - width) / 2
        spacing: Look.xl
    }
}
