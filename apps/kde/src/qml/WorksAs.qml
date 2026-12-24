import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// What a new agent would work as, for one repository and computer (accounts.preview). AWS is asked only by the button.
Flow {
    id: line
    property string repoPath
    property string host: "local"
    /// The form is on screen: nothing is asked otherwise.
    property bool wanted: false
    property string prefix: "sheetMark_"
    property string askName: "sheetAskAws"
    spacing: Kirigami.Units.smallSpacing
    readonly property var preview: app.account.revision >= 0 ? app.account.previewOf(repoPath, host) : ({})
    readonly property string asked: wanted && app.account.supported ? repoPath + "\n" + host : ""
    onAskedChanged: if (asked !== "") wait.restart()
    Component.onCompleted: if (asked !== "") wait.restart()
    Timer { id: wait; interval: 300; onTriggered: app.account.previewFor(line.repoPath, line.host) }
    PlainLine { visible: !line.preview.loaded; opacity: 0.7; text: "Not known yet" }
    AccountMarks { width: parent.width; account: line.preview.account || ({}); prefix: line.prefix }
    QQC2.Button { objectName: line.askName; visible: line.preview.askable === true; enabled: line.preview.asking !== true; text: line.preview.asking === true ? "Asking AWS\u2026" : "Ask AWS"; flat: true; onClicked: app.account.previewFor(line.repoPath, line.host, true) }
}
