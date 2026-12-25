import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Which files the agent read, changed and never opened (app.files).
ColumnLayout {
    id: tab
    objectName: "filesTab"
    property var agent: ({})
    spacing: Kirigami.Units.smallSpacing
    readonly property var view: app.files.revision >= 0 ? app.files.view : ({})
    /// The path whose "Read it first" words are being looked at.
    property string telling: ""
    readonly property string tellKey: telling !== "" ? "files:" + telling + ":" + agent.id : ""
    Binding { target: app.tell; property: "inPanel"; value: app.panel === "files" ? tab.tellKey : "" }

    // Asked only while this panel is looked at.
    readonly property bool looking: app.panel === "files" && app.windowShown
    function watch() { if (agent.id) app.files.showFor(agent.id, looking) }
    onLookingChanged: watch()
    onAgentChanged: { if (shownFor !== agent.id) { shownFor = agent.id || ""; telling = ""; search.text = "" } watch() }
    property string shownFor: ""
    Component.onCompleted: { shownFor = agent.id || ""; watch() }
    // The words go with the field: closing the panel ends the search.
    Component.onDestruction: {
        app.tell.inPanel = ""
        if (shownFor !== "") { app.files.showFor(shownFor, false); app.files.setQuery("") }
    }

    Kirigami.SearchField {
        id: search
        objectName: "filesSearch"
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        placeholderText: "Did it open \u2026?"
        onTextChanged: app.files.setQuery(text)
    }
    RowLayout {
        Layout.leftMargin: Kirigami.Units.largeSpacing
        Layout.rightMargin: Kirigami.Units.largeSpacing
        visible: tab.view.readsKnown === true
        QQC2.Label { text: "Never opened among:" }
        QQC2.ComboBox {
            objectName: "filesAgainst"
            Layout.fillWidth: true
            textRole: "label"
            model: [{ id: "near", label: "Files next to those it worked on" }, { id: "given", label: "Files you gave it" }, { id: "all", label: "The whole repository" }]
            currentIndex: Math.max(0, ["near", "given", "all"].indexOf(tab.view.against))
            onActivated: (index) => app.files.setAgainst(model[index].id)
        }
    }
    PlainLine { Layout.fillWidth: true; Layout.leftMargin: Kirigami.Units.largeSpacing; opacity: 0.7; font: Kirigami.Theme.smallFont; text: tab.view.since || "" }
    PlainLine { objectName: "filesError"; Layout.fillWidth: true; Layout.leftMargin: Kirigami.Units.largeSpacing; color: Kirigami.Theme.negativeTextColor; text: tab.view.error || "" }
    ListView {
        id: list
        objectName: "filesList"
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        model: app.files.rowIds
        QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
        delegate: ColumnLayout {
            id: delegate
            required property string copyId
            readonly property var row: app.files.revision >= 0 ? app.files.item(copyId) : ({})
            objectName: "fileRow_" + copyId
            width: list.width
            spacing: 0
            Kirigami.Heading {
                visible: delegate.row.kind === "head"
                Layout.fillWidth: true
                Layout.margins: Kirigami.Units.largeSpacing
                Layout.bottomMargin: 0
                level: 5
                textFormat: Text.PlainText
                text: delegate.row.title || ""
            }
            PlainLine {
                visible: delegate.row.kind === "note"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                opacity: 0.7
                font: Kirigami.Theme.smallFont
                text: delegate.row.text || ""
            }
            RowLayout {
                visible: delegate.row.kind === "file"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.smallSpacing
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    PlainLine {
                        objectName: "filePath_" + delegate.copyId
                        Layout.fillWidth: true
                        font.family: "monospace"
                        opacity: delegate.row.outside ? 0.6 : 1
                        text: delegate.row.shown || ""
                    }
                    PlainLine { Layout.fillWidth: true; opacity: 0.7; font: Kirigami.Theme.smallFont; text: delegate.row.detail || "" }
                }
                QQC2.ToolButton {
                    objectName: "fileTell_" + delegate.copyId
                    visible: delegate.row.canTell === true
                    text: "Tell the agent"
                    onClicked: tab.telling = delegate.row.path
                }
                QQC2.ToolButton {
                    objectName: "fileRead_" + delegate.copyId
                    visible: app.logReader.supported && !!delegate.row.read
                    text: "Read"
                    Accessible.name: "Read " + (delegate.row.shown || "") + " in the log reader"
                    onClicked: app.readFile(tab.agent.id, delegate.row.read)
                }
                QQC2.ToolButton {
                    objectName: "fileOpen_" + delegate.copyId
                    visible: delegate.row.canOpen === true
                    enabled: app.editor() !== ""
                    icon.name: "document-open"
                    text: enabled ? "Open in your editor" : "No editor found: VS Code or Kate"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: text
                    onClicked: app.openAgentFile(tab.agent.id, delegate.row.path)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                }
                QQC2.ToolButton {
                    objectName: "fileCopy_" + delegate.copyId
                    icon.name: "edit-copy"
                    text: "Copy path"
                    display: QQC2.AbstractButton.IconOnly
                    Accessible.name: text
                    onClicked: app.files.copyPath(delegate.copyId)
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                }
            }
        }
    }
    // The owner sends it, or does not.
    Loader {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        active: tab.telling !== ""
        visible: active
        sourceComponent: TellField {
            key: tab.tellKey
            receiver: tab.agent.id || ""
            receiverName: tab.agent.name || ""
            prefill: "Read " + tab.telling + " before you go on."
            fieldName: "filesTell"
        }
    }
}
