import QtQuick
import org.kde.kirigami as Kirigami

/// An icon in one colour, so that coloured and plain icons of the theme look alike.
Kirigami.Icon {
    property int size: 18
    implicitWidth: Look.size(size); implicitHeight: implicitWidth
    isMask: true
    color: Look.quiet
}
