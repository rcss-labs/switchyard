import QtQuick
import QtQuick.Controls as QQC2

/// A line of words from outside: shown as they are, wrapped, hidden when empty.
QQC2.Label {
    textFormat: Text.PlainText
    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
    visible: text !== ""
}
