#pragma once

#include <QMetaType>
#include <QString>

/// Where the desktop's search can lead (docs/api.md "Desktop search"). Opening a place never acts.
struct Place {
    enum Kind { Show, Agent, Ask, Item, New, Questions };
    Kind kind = Show;
    QString id; ///< of the agent or the Inbox item; empty for the others
};
Q_DECLARE_METATYPE(Place)

/// Anything that is no place only shows the window.
Place parsePlace(const QString &text);
/// The text for the New agent form: line breaks and tabs become spaces, other control characters are dropped,
/// trimmed and cut at 2,000 characters (Unicode scalar values).
QString cleanText(const QString &text);

/// What a start was asked to open: SWITCHYARD_OPEN and SWITCHYARD_OPEN_TEXT, as they were written.
struct PlaceAsked {
    QString place, text;
};
/// Reads them and takes them out of the environment, so that nothing started later inherits them.
PlaceAsked takePlaceFromEnvironment();
