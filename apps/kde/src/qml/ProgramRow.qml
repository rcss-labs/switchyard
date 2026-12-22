import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtCore
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The path of one agent program (`claude` or `codex`) with Choose, a way back to automatic, and what Core is using.
ColumnLayout {
    id: row
    property string agent
    property alias text: field.text
    /// What Core answered for this agent in agents.programs, or null.
    readonly property var info: {
        for (const p of app.programs) if (p.agent === agent) return p
        return null
    }
    readonly property bool loading: app.programsState === "loading"
    readonly property string statusText: {
        if (!info) return ""
        if (info.source === "missing") return "Not found. Install it or choose it here." // Core's own text is only "claude was not found"
        if (info.problem) return info.problem
        return (info.source === "setting" ? "Using: " : "Found: ") + (info.path || "")
    }
    readonly property bool warning: info !== null && (!!info.problem || info.source === "missing")
    // An older Core does not know agents.programs: only the status line goes away.
    readonly property bool statusVisible: loading || (app.programsState === "ready" && info !== null)
    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        QQC2.TextField {
            id: field
            objectName: row.agent + "PathField"
            Layout.fillWidth: true
            font.family: "monospace"
            placeholderText: "Found automatically"
            Accessible.name: (row.agent === "codex" ? "Codex" : "Claude Code") + " program"
        }
        QQC2.Button { objectName: row.agent + "ChooseButton"; text: "Choose\u2026"; icon.name: "document-open"; onClicked: chooser.open() }
        QQC2.Button {
            objectName: row.agent + "AutoButton"
            text: "Automatic"
            icon.name: "edit-clear"
            enabled: field.text !== ""
            onClicked: field.text = ""
        }
    }
    RowLayout {
        objectName: row.agent + "ProgramStatus"
        visible: row.statusVisible
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        QQC2.BusyIndicator { visible: row.loading; running: visible; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
        Kirigami.Icon { visible: !row.loading && row.warning; source: "dialog-warning"; implicitWidth: Kirigami.Units.iconSizes.small; implicitHeight: implicitWidth }
        QQC2.Label {
            objectName: row.agent + "ProgramStatusText"
            Layout.fillWidth: true
            Layout.maximumWidth: Kirigami.Units.gridUnit * 30
            textFormat: Text.PlainText // the text comes from Core
            wrapMode: Text.WrapAnywhere
            opacity: row.warning ? 1 : 0.75
            color: row.warning && !row.loading ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.textColor
            font.family: row.warning || row.loading ? Kirigami.Theme.defaultFont.family : "monospace"
            text: row.loading ? "Looking for it\u2026" : row.statusText
        }
    }
    // ~/.local/bin/claude is a link that changes with every update: keep the path as chosen, never resolve it.
    FileDialog {
        id: chooser
        title: row.agent === "codex" ? "Choose Codex" : "Choose Claude Code"
        options: FileDialog.DontResolveSymlinks
        currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation) + "/.local/bin"
        onAccepted: field.text = decodeURIComponent(selectedFile.toString().replace(/^file:\/\//, ""))
    }
}
