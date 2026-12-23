import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import Switchyard.Native

/// The full task of one box of the workers diagram and what it did last.
ColumnLayout {
    id: details
    objectName: "workerDetails"
    spacing: 0
    readonly property var wc: app.workers
    readonly property var worker: wc.selectedWorker
    readonly property var detail: wc.detail
    readonly property string task: detail.task || ""
    /// A long task must not push the steps out of sight.
    readonly property bool longTask: task.length > 320 || task.split("\n").length > 5
    property bool wholeTask: false
    Connections {
        target: details.wc
        function onSelectionChanged() { if (details.shownId !== details.wc.selected) { details.shownId = details.wc.selected; details.wholeTask = false; scroll.contentItem.contentY = 0 } }
    }
    property string shownId: ""

    Kirigami.Separator { Layout.fillWidth: true }
    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing
        WorkerMark {
            Layout.alignment: Qt.AlignTop
            Layout.topMargin: Kirigami.Units.smallSpacing
            implicitWidth: 12
            implicitHeight: 12
            workerState: details.worker.state || ""
            kind: details.worker.kind || ""
            color: workerState === "failed" ? Kirigami.Theme.negativeTextColor
                : workerState === "waiting" ? (details.worker.id === "main" && app.selectedAgent.finishedTurn === true ? Brand.teal : Kirigami.Theme.neutralTextColor)
                : workerState === "running" ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            QQC2.Label {
                Layout.fillWidth: true
                text: details.worker.title || ""
                textFormat: Text.PlainText
                font.bold: true
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
            }
            QQC2.Label {
                Layout.fillWidth: true
                text: [details.worker.subtitle, details.worker.role, details.worker.stateWord].filter(t => !!t).join(" \u00b7 ")
                textFormat: Text.PlainText
                font: Kirigami.Theme.smallFont
                opacity: 0.75
                elide: Text.ElideRight
            }
        }
        QQC2.ToolButton {
            objectName: "workerDetailsClose"
            Layout.alignment: Qt.AlignTop
            icon.name: "window-close"
            text: "Close details"
            Accessible.name: text
            display: QQC2.AbstractButton.IconOnly
            onClicked: details.wc.select("")
            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered
        }
    }
    Kirigami.Separator { Layout.fillWidth: true }
    QQC2.ScrollView {
        id: scroll
        objectName: "workerDetailsScroll"
        Layout.fillWidth: true
        Layout.fillHeight: true
        contentWidth: availableWidth
        ColumnLayout {
            width: scroll.availableWidth - Kirigami.Units.largeSpacing * 2
            x: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.smallSpacing
            QQC2.BusyIndicator {
                Layout.alignment: Qt.AlignHCenter
                visible: details.detail.task === undefined
                running: visible
            }
            QQC2.Label {
                visible: details.detail.task !== undefined
                Layout.topMargin: Kirigami.Units.smallSpacing
                text: "Task"
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                Accessible.role: Accessible.Heading
            }
            // Cut after five lines until asked for.
            QQC2.Label {
                visible: details.longTask && !details.wholeTask
                Layout.fillWidth: true
                text: details.task
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 5
                elide: Text.ElideRight
            }
            TextEdit {
                visible: details.task !== "" && (!details.longTask || details.wholeTask)
                Layout.fillWidth: true
                text: details.task
                textFormat: TextEdit.PlainText
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                color: Kirigami.Theme.textColor
                selectionColor: Kirigami.Theme.highlightColor
                selectedTextColor: Kirigami.Theme.highlightedTextColor
                font: Kirigami.Theme.defaultFont
            }
            Kirigami.LinkButton {
                visible: details.longTask
                text: details.wholeTask ? "Show less" : "Show the whole task"
                onClicked: details.wholeTask = !details.wholeTask
            }
            QQC2.Label {
                visible: details.detail.task !== undefined && details.task === ""
                text: "Not recorded."
                opacity: 0.7
            }
            QQC2.Label {
                visible: details.detail.steps !== undefined
                Layout.topMargin: Kirigami.Units.largeSpacing
                text: "Latest steps"
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                Accessible.role: Accessible.Heading
            }
            QQC2.Label {
                visible: details.detail.steps !== undefined && details.detail.steps.length === 0
                text: "None yet."
                opacity: 0.7
            }
            Repeater {
                model: details.detail.steps || []
                delegate: RowLayout {
                    id: step
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    QQC2.Label {
                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 4
                        text: step.modelData.time
                        textFormat: Text.PlainText
                        font: Kirigami.Theme.smallFont
                        opacity: 0.7
                    }
                    QQC2.Label {
                        Layout.fillWidth: true
                        text: step.modelData.text
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                    }
                }
            }
            Item { implicitHeight: Kirigami.Units.largeSpacing }
        }
    }
}
