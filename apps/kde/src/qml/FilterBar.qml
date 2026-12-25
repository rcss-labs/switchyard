import QtQuick
import QtQuick.Layouts

/// The second row of a page's header: its filters, on the page's margins, wrapping when they do not fit.
Item {
    default property alias content: flow.data
    Layout.fillWidth: true
    implicitHeight: flow.implicitHeight + Look.m * 2
    Flow { id: flow; x: Look.xl; y: Look.m; width: parent.width - Look.xl * 2; spacing: Look.s }
    Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Look.line }
}
