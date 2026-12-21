import QtQuick
import QtQuick.Controls as QQC2

/// Renders third-party Markdown safely: no remote images, no HTML, and a link opens only after a click and only
/// when it is http, https or mailto. Put it inside a ScrollView.
QQC2.TextArea {
    property string markdown
    readOnly: true
    wrapMode: TextEdit.Wrap
    textFormat: TextEdit.MarkdownText
    text: app.safeMarkdown(markdown)
    background: null
    onLinkActivated: (link) => app.openLink(link)
}
