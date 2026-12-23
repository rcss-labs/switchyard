import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts

/// Open the agent that has a conversation, continue it, or why neither.
RowLayout {
    id: buttons
    property string key: ""
    property string sessionId: ""
    property bool gone: false
    property bool folderExists: true
    property string folder: ""
    signal openAgent(string id)

    QQC2.Button {
        objectName: "openAgent_" + buttons.key
        visible: buttons.sessionId !== ""
        text: "Open agent"
        onClicked: buttons.openAgent(buttons.sessionId)
    }
    QQC2.Label { visible: buttons.sessionId === "" && buttons.gone; text: "The original is gone"; opacity: 0.7 }
    QQC2.Button {
        objectName: "continue_" + buttons.key
        visible: buttons.sessionId === "" && !buttons.gone && buttons.folderExists
        enabled: !app.search.continuing
        text: "Continue from here"
        icon.name: "media-playback-start"
        onClicked: app.search.continueFrom(buttons.key)
    }
    QQC2.Label { visible: buttons.sessionId === "" && !buttons.gone && !buttons.folderExists; text: "Its folder is gone"; opacity: 0.7 }
    QQC2.Button {
        objectName: "continueElsewhere_" + buttons.key
        visible: buttons.sessionId === "" && !buttons.gone && !buttons.folderExists
        enabled: !app.search.continuing
        text: "Continue in another folder\u2026"
        onClicked: choose.open()
    }
    FolderDialog {
        id: choose
        title: buttons.folder + " is gone. Choose the folder to continue in."
        onAccepted: app.search.continueFrom(buttons.key, decodeURIComponent(selectedFolder.toString().replace(/^file:\/\//, "")))
    }
}
