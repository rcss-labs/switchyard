import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Fetches one API method for an agent and shows loading, error, empty and content states.
/// `reload()` is called when `agentId` or `reloadKey` changes. The `delegate` root gets a `result` property.
Item {
    id: root
    property string method
    property string agentId
    property var extraParams: ({})
    property var reloadKey
    /// False while the tab is not the one on screen; becoming true fetches again, so it never shows what was true earlier.
    property bool active: true
    property string emptyTitle: "Nothing here yet"
    property string emptyText: ""
    property bool loading: false
    property string error: ""
    property var result: null
    property Component delegate
    /// Return true when `result` has nothing to show.
    property var isEmpty: function(r) { return r === null || r === undefined }

    function reload() {
        if (!agentId) return
        loading = true
        const params = Object.assign({ id: agentId }, extraParams)
        app.call(method, params, function(ok, res, message) {
            loading = false
            if (!ok) { error = message; return }
            error = ""
            result = res
        })
    }
    onAgentIdChanged: { result = null; error = ""; reload() }
    onReloadKeyChanged: reload()
    onActiveChanged: if (active) reload()
    Component.onCompleted: reload()

    QQC2.BusyIndicator { anchors.centerIn: parent; running: root.loading && root.result === null; visible: running }
    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        visible: root.error !== ""
        icon.name: "dialog-error"
        text: "Could not load"
        explanation: app.plainText(root.error)
        helpfulAction: Kirigami.Action { text: "Retry"; icon.name: "view-refresh"; onTriggered: root.reload() }
    }
    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        visible: root.error === "" && !root.loading && root.result !== null && root.isEmpty(root.result)
        icon.name: "document-new"
        text: app.plainText(root.emptyTitle)
        explanation: app.plainText(root.emptyText)
    }
    Loader {
        id: loader
        anchors.fill: parent
        active: root.error === "" && root.result !== null && !root.isEmpty(root.result)
        sourceComponent: root.delegate
    }
    // The delegate's root item declares `property var result`.
    Binding { target: loader.item; property: "result"; value: root.result; when: loader.item !== null }
}
