import QtQuick
import QtQuick.Controls as QQC2

QQC2.ScrollView {
    property var result
    QQC2.TextArea {
        readOnly: true
        wrapMode: TextEdit.Wrap
        textFormat: TextEdit.MarkdownText
        text: result && result.markdown ? result.markdown : ""
        onLinkActivated: (link) => Qt.openUrlExternally(link)
        background: null
    }
}
