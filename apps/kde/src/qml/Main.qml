import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ApplicationItem {
    id: root
    Binding { target: Look; property: "dark"; value: root.Kirigami.Theme.backgroundColor.hslLightness < 0.5 }
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    pageStack.initialPage: Kirigami.Page {
        padding: 0
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None
        title: "Switchyard"
        MainView { anchors.fill: parent }
    }
}
