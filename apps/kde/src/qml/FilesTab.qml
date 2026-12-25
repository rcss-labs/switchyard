import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Which files the agent read, changed and never opened (app.files).
ColumnLayout {
    id: tab
    objectName: "filesTab"
    property var agent: ({})
    spacing: Look.s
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

    EntryField {
        id: search
        objectName: "filesSearch"
        Layout.fillWidth: true
        Layout.margins: Look.l
        Layout.topMargin: Look.m
        Layout.bottomMargin: 0
        iconName: "search"
        rightPadding: Look.control
        placeholderText: "Did it open \u2026?"
        Accessible.name: "Search the files"
        onTextChanged: app.files.setQuery(text)
        Shortcut { sequences: [StandardKey.Find]; onActivated: search.forceActiveFocus() }
        ActionButton {
            anchors { right: parent.right; rightMargin: Look.xs; verticalCenter: parent.verticalCenter }
            visible: search.text !== ""
            implicitHeight: Look.size(26)
            implicitWidth: Look.size(26)
            kind: "ghost"
            icon.name: "edit-clear"
            tip: "Clear the search"
            onClicked: search.clear()
        }
    }
    RowLayout {
        Layout.leftMargin: Look.l
        Layout.rightMargin: Look.l
        spacing: Look.s
        visible: tab.view.readsKnown === true
        Words { text: "Never opened among:" }
        Dropdown {
            objectName: "filesAgainst"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            textRole: "label"
            model: [{ id: "near", label: "Files next to those it worked on" }, { id: "given", label: "Files you gave it" }, { id: "all", label: "The whole repository" }]
            currentIndex: Math.max(0, ["near", "given", "all"].indexOf(tab.view.against))
            Accessible.name: "Never opened among"
            onActivated: (index) => app.files.setAgainst(model[index].id)
        }
    }
    PlainLine { Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; color: Look.quiet; font.pixelSize: Look.small; text: tab.view.since || "" }
    PlainLine { objectName: "filesError"; Layout.fillWidth: true; Layout.leftMargin: Look.l; Layout.rightMargin: Look.l; color: Look.toneInk("bad"); text: tab.view.error || "" }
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
            Words {
                visible: delegate.row.kind === "head"
                Layout.fillWidth: true
                Layout.margins: Look.l
                Layout.bottomMargin: Look.xs
                font.weight: Font.DemiBold
                text: delegate.row.title || ""
            }
            PlainLine {
                visible: delegate.row.kind === "note"
                Layout.fillWidth: true
                Layout.leftMargin: Look.l
                Layout.rightMargin: Look.l
                color: Look.quiet
                font.pixelSize: Look.small
                text: delegate.row.text || ""
            }
            RowLayout {
                visible: delegate.row.kind === "file"
                Layout.fillWidth: true
                Layout.leftMargin: Look.l
                Layout.rightMargin: Look.m
                Layout.bottomMargin: Look.xs
                spacing: Look.xs
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Look.xs
                    PlainLine {
                        objectName: "filePath_" + delegate.copyId
                        Layout.fillWidth: true
                        font.family: "monospace"
                        color: delegate.row.outside ? Look.quiet : Look.ink
                        text: delegate.row.shown || ""
                    }
                    PlainLine { Layout.fillWidth: true; color: Look.quiet; font.pixelSize: Look.small; text: delegate.row.detail || "" }
                }
                ActionButton {
                    objectName: "fileTell_" + delegate.copyId
                    kind: "ghost"
                    visible: delegate.row.canTell === true
                    text: "Tell the agent"
                    onClicked: tab.telling = delegate.row.path
                }
                ActionButton {
                    objectName: "fileRead_" + delegate.copyId
                    kind: "ghost"
                    visible: app.logReader.supported && !!delegate.row.read
                    text: "Read"
                    Accessible.name: "Read " + (delegate.row.shown || "") + " in the log reader"
                    onClicked: app.readFile(tab.agent.id, delegate.row.read)
                }
                // A button that is off gets no hover: the item around it says why.
                Item {
                    visible: delegate.row.canOpen === true
                    implicitWidth: open.implicitWidth
                    implicitHeight: open.implicitHeight
                    HoverHandler { id: why }
                    QQC2.ToolTip.visible: why.hovered && !open.enabled
                    QQC2.ToolTip.text: "No editor found: VS Code or Kate"
                    ActionButton {
                        id: open
                        objectName: "fileOpen_" + delegate.copyId
                        anchors.fill: parent
                        kind: "ghost"
                        enabled: app.editor() !== ""
                        icon.name: "document-open"
                        tip: enabled ? "Open in your editor" : ""
                        Accessible.name: enabled ? "Open in your editor" : "No editor found: VS Code or Kate"
                        onClicked: app.openAgentFile(tab.agent.id, delegate.row.path)
                    }
                }
                ActionButton {
                    objectName: "fileCopy_" + delegate.copyId
                    kind: "ghost"
                    icon.name: "edit-copy"
                    tip: "Copy path"
                    onClicked: app.files.copyPath(delegate.copyId)
                }
            }
        }
    }
    // The owner sends it, or does not.
    Loader {
        Layout.fillWidth: true
        Layout.margins: Look.l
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
