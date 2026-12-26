import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtCore
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// The path of one agent program (`claude`, `codex` or `opencode`) with Choose, a way back to automatic, and what Core is using.
ColumnLayout {
    id: row
    property string agent
    property alias text: field.text
    readonly property string name: app.kindByWire[agent] ? app.kindByWire[agent].name : agent
    /// What hosts.check answered about the program on this computer, or null; only OpenCode's row asks.
    property var check: null
    readonly property var providers: check && check.providers !== undefined ? check.providers : null
    /// Core's words for why it cannot be used, or that the version is newer than the one tried.
    readonly property string checkProblem: !check ? "" : check.problem ? (check.problem.startsWith("No stored login") ? "" : check.problem) // said below
        : check.too_old === true ? "This is OpenCode 1. Switchyard needs OpenCode 2." : ""
    readonly property string checkText: {
        if (!check || check.found === false) return ""
        const parts = []
        if (check.version) parts.push(check.version)
        if (providers && providers.length > 0 && check.too_old !== true)
            parts.push(providers.length + (providers.length === 1 ? " provider connected: " : " providers connected: ") + providers.join(", "))
        return parts.join(" \u00b7 ")
    }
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
    spacing: Look.s

    RowLayout {
        Layout.fillWidth: true
        spacing: Look.s
        EntryField {
            id: field
            objectName: row.agent + "PathField"
            Layout.fillWidth: true
            implicitWidth: 100
            mono: true
            placeholderText: "Found automatically"
            Accessible.name: row.name + " program"
        }
        ActionButton { objectName: row.agent + "ChooseButton"; text: "Choose\u2026"; Accessible.name: "Choose the " + row.name + " program"; onClicked: chooser.open() }
        ActionButton {
            objectName: row.agent + "AutoButton"
            text: "Automatic"
            Accessible.name: "Find " + row.name + " automatically"
            enabled: field.text !== ""
            onClicked: field.text = ""
        }
    }
    RowLayout {
        objectName: row.agent + "ProgramStatus"
        visible: row.statusVisible
        Layout.fillWidth: true
        spacing: Look.s
        QQC2.BusyIndicator { visible: row.loading; running: visible; implicitWidth: Look.size(16); implicitHeight: implicitWidth }
        Glyph { visible: !row.loading && row.warning; source: "dialog-warning"; size: 16; color: Look.toneInk("attention") }
        Words {
            objectName: row.agent + "ProgramStatusText"
            Layout.fillWidth: true
            wrapMode: Text.WrapAnywhere
            quiet: !row.warning
            color: row.warning && !row.loading ? Look.toneInk("attention") : quiet ? Look.quiet : Look.ink
            font.family: row.warning || row.loading ? Application.font.family : "monospace"
            font.pixelSize: Look.size(13)
            text: row.loading ? "Looking for it\u2026" : row.statusText // the text comes from Core: Words is plain
        }
    }
    Words {
        objectName: row.agent + "CheckText"
        visible: text !== ""
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        quiet: true
        small: true
        text: row.checkText
    }
    Words {
        objectName: row.agent + "Problem"
        visible: text !== ""
        Layout.fillWidth: true
        wrapMode: Text.Wrap
        color: Look.toneInk("attention")
        text: row.checkProblem
    }
    ColumnLayout {
        visible: row.providers !== null && row.providers.length === 0 && row.check.too_old !== true
        Layout.fillWidth: true
        spacing: Look.xs
        Words {
            objectName: row.agent + "LoginNote"
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            quiet: true
            small: true
            text: "No stored login. Providers in your OpenCode configuration are not listed."
        }
        Words { text: "To connect one, run:"; quiet: true; small: true }
        // Read-only but selectable, by keyboard too: the owner copies the command.
        TextEdit {
            objectName: row.agent + "LoginCommand"
            Layout.fillWidth: true
            text: "opencode auth login"
            readOnly: true
            selectByMouse: true
            selectByKeyboard: true
            activeFocusOnTab: true
            textFormat: TextEdit.PlainText
            font.family: "monospace"
            font.pixelSize: Look.size(13)
            font.underline: activeFocus
            color: Look.ink
            selectionColor: Brand.signalOrange
            selectedTextColor: Brand.carbon
            Accessible.name: "Command that connects a provider"
            Keys.onTabPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
            Keys.onBacktabPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)
        }
    }
    // ~/.local/bin/claude is a link that changes with every update: keep the path as chosen, never resolve it.
    FileDialog {
        id: chooser
        title: "Choose " + row.name
        options: FileDialog.DontResolveSymlinks
        currentFolder: StandardPaths.writableLocation(StandardPaths.HomeLocation) + "/.local/bin"
        onAccepted: field.text = app.localPath(selectedFile)
    }
}
