import QtQuick
import QtQuick.Controls as QQC2

QQC2.ScrollView {
    property var result
    MarkdownView { markdown: result && result.markdown ? result.markdown : "" }
}
