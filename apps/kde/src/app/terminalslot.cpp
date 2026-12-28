#include "terminalslot.h"

#include "diffhighlighter.h"
#include "graphs.h"
#include "terminalbridge.h"

#include <QtQml/qqml.h>

TerminalSlot::TerminalSlot(QQuickItem *parent) : QQuickItem(parent) {}

TerminalSlot::~TerminalSlot()
{
    if (s_bridge) s_bridge->setSlot({}, false, 0, 0, this);
}

void TerminalSlot::setActive(bool active)
{
    if (m_active == active) return;
    m_active = active;
    Q_EMIT activeChanged();
    report();
}

void TerminalSlot::setCoveredWidth(qreal width)
{
    if (qFuzzyCompare(m_covered, width)) return;
    m_covered = width;
    Q_EMIT coveredWidthChanged();
    report();
}

void TerminalSlot::setCoveredHeight(qreal height)
{
    if (qFuzzyCompare(m_coveredTop, height)) return;
    m_coveredTop = height;
    Q_EMIT coveredHeightChanged();
    report();
}

void TerminalSlot::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickItem::geometryChange(newGeometry, oldGeometry);
    report();
}

void TerminalSlot::itemChange(ItemChange change, const ItemChangeData &value)
{
    QQuickItem::itemChange(change, value);
    // A bar that comes or goes above moves an ancestor, which changes nothing here: the chain is whole once in a window.
    if (change == ItemSceneChange && value.window)
        for (QQuickItem *above = parentItem(); above; above = above->parentItem()) {
            connect(above, &QQuickItem::xChanged, this, &TerminalSlot::report, Qt::UniqueConnection);
            connect(above, &QQuickItem::yChanged, this, &TerminalSlot::report, Qt::UniqueConnection);
        }
    if (change == ItemVisibleHasChanged || change == ItemSceneChange) report();
}

void TerminalSlot::report()
{
    if (!s_bridge) return;
    const QRectF scene = mapRectToScene(QRectF(0, 0, width(), height()));
    s_bridge->setSlot(scene.toAlignedRect(), m_active && isVisible() && window() && width() > 8 && height() > 8, qRound(m_covered), qRound(m_coveredTop), this);
}

void registerSwitchyardQmlTypes()
{
    qmlRegisterType<TerminalSlot>("Switchyard.Native", 1, 0, "TerminalSlot");
    qmlRegisterType<LineGraph>("Switchyard.Native", 1, 0, "LineGraph");
    qmlRegisterType<ArcGauge>("Switchyard.Native", 1, 0, "ArcGauge");
    qmlRegisterType<WorkerLines>("Switchyard.Native", 1, 0, "WorkerLines");
    qmlRegisterType<WorkerMark>("Switchyard.Native", 1, 0, "WorkerMark");
    qmlRegisterType<DiffHighlighter>("Switchyard.Native", 1, 0, "DiffHighlighter");
    qmlRegisterType<LaneStrip>("Switchyard.Native", 1, 0, "LaneStrip");
}
