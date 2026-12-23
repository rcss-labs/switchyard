// QML item that marks where the terminal widget is drawn. It paints nothing; it reports its window
// rectangle to the TerminalBridge whenever it moves, resizes or changes visibility.
#pragma once

#include <QQuickItem>

class TerminalBridge;

/// Registers TerminalSlot for QML as `import Switchyard.Native`.
void registerSwitchyardQmlTypes();

class TerminalSlot : public QQuickItem {
    Q_OBJECT
    /// False while an overlay (dialog, sheet) is open: the widget is hidden, not closed.
    Q_PROPERTY(bool active READ active WRITE setActive NOTIFY activeChanged)
    /// How much of the slot, from the right, a panel covers. The widget is not drawn there and keeps its size.
    Q_PROPERTY(qreal coveredWidth READ coveredWidth WRITE setCoveredWidth NOTIFY coveredWidthChanged)
public:
    explicit TerminalSlot(QQuickItem *parent = nullptr);
    ~TerminalSlot() override;
    static void setBridge(TerminalBridge *bridge) { s_bridge = bridge; }
    bool active() const { return m_active; }
    void setActive(bool active);
    qreal coveredWidth() const { return m_covered; }
    void setCoveredWidth(qreal width);

Q_SIGNALS:
    void activeChanged();
    void coveredWidthChanged();

protected:
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;

private:
    void report();
    bool m_active = false;
    qreal m_covered = 0;
    static inline TerminalBridge *s_bridge = nullptr;
};
