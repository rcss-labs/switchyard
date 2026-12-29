import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// What stands above an agent's terminal about it. It takes what it needs up to a limit and scrolls beyond, so that
/// it never decides how tall the page is.
QQC2.ScrollView {
    id: notices
    required property var agent
    /// The most it may take of the page.
    property real limit: 300
    /// Core would take a switch of this agent: the limit line then offers the other engines.
    property bool offered: true
    signal continueAsked(string engine, string name)
    Layout.preferredHeight: Math.min(limit, column.implicitHeight)
    Layout.maximumHeight: Layout.preferredHeight
    contentWidth: availableWidth
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
    readonly property string stopLine: app.limits.revision >= 0 && notices.agent.id ? app.limits.stopLine(notices.agent.id, app.limits.now) : ""

    /// Words typed for this agent whose bar or card is gone: they stay in sight until sent or discarded.
    readonly property var strays: app.tell.revision >= 0 && agent.id
        ? app.tell.unsent(agent.id).filter(key => !placed(key)) : []
    readonly property var files: app.collisions.revision >= 0 && agent.id ? app.collisions.cardsFor(agent.id) : []
    function placed(key) {
        if (key.startsWith("circles:")) return circles.shows
        if (key.startsWith("files:")) return key === app.tell.inPanel
        if (files.length && key === files[0].key) return files[0].action === "tell"
        return false
    }

    ColumnLayout {
        id: column
        width: notices.availableWidth
        spacing: 0
        Words {
            objectName: "agentLimitLine"
            Layout.fillWidth: true
            Layout.margins: Look.m
            Layout.leftMargin: Look.xl
            Layout.rightMargin: Look.xl
            visible: text !== ""
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: notices.stopLine
        }
        LimitOffers {
            objectName: "limitOffersRow"
            agent: notices.agent
            active: notices.stopLine !== "" && notices.offered && app.engineSwitch.supported && !notices.agent.switchPhase
            onContinueAsked: (engine, name) => notices.continueAsked(engine, name)
        }
        CirclesBar {
            id: circles
            Layout.fillWidth: true
            agent: notices.agent
            onShowTries: tries.show(notices.agent.id)
        }
        CollisionCard {
            visible: notices.files.length > 0
            Layout.fillWidth: true
            card: notices.files[0] || ({})
        }
        ActionButton {
            objectName: "collisionMoreFiles"
            visible: notices.files.length > 1
            kind: "ghost"
            Layout.leftMargin: Look.m
            text: (notices.files.length - 1) + (notices.files.length === 2 ? " more file\u2026" : " more files\u2026")
            onClicked: app.collisions.panelOpen = true
        }
        Repeater {
            model: notices.strays.length
            ColumnLayout {
                id: stray
                required property int index
                readonly property string key: notices.strays[index] || ""
                Layout.fillWidth: true
                Layout.margins: Look.m
                Layout.leftMargin: Look.xl
                Layout.rightMargin: Look.xl
                spacing: Look.s
                RowLayout {
                    spacing: Look.s
                    Words { objectName: "strayNote"; Layout.fillWidth: true; wrapMode: Text.Wrap; text: "Words you wrote for this agent are not sent." }
                    ActionButton { objectName: "strayDiscard"; text: "Discard"; kind: "ghost"; onClicked: app.tell.forget(stray.key) }
                }
                // Looked at a turn later: the field that had the keyboard may still be on its way to another place.
                // A timer of this row dies with it, where a deferred call would outlive the row and find no app.
                Timer { id: later; interval: 0; onTriggered: if (app.tell.typing === stray.key) field.take() }
                function takeOver() { later.restart() }
                onKeyChanged: takeOver()
                Component.onCompleted: takeOver()
                TellField {
                    id: field
                    Layout.fillWidth: true
                    key: stray.key
                    fieldName: "strayText"
                    receiver: notices.agent.id || ""
                    receiverName: notices.agent.name || ""
                }
            }
        }
    }
    // The tries are those of one agent.
    readonly property string agentId: agent.id || ""
    onAgentIdChanged: tries.close()
    CircleTries { id: tries }
}
