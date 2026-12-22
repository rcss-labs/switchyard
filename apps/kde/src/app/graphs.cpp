#include "graphs.h"

#include <QPainter>
#include <QPainterPath>
#include <cmath>

LineGraph::LineGraph(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    setAntialiasing(true);
    setOpaquePainting(false);
}

void LineGraph::setLines(const QVariantList &lines)
{
    m_lines = lines;
    m_parsed.clear();
    for (const auto &v : lines) {
        const auto map = v.toMap();
        Line line;
        line.color = map.value(QStringLiteral("color")).value<QColor>();
        for (const auto &s : map.value(QStringLiteral("values")).toList()) {
            const bool ok = s.isValid() && !s.isNull() && s.canConvert<double>();
            line.present << ok;
            line.values << (ok ? s.toDouble() : 0.0);
        }
        m_parsed << line;
    }
    emit linesChanged();
    update();
}

void LineGraph::setMaxValue(double max)
{
    if (max == m_max) return;
    m_max = max;
    emit maxValueChanged();
    update();
}

void LineGraph::paint(QPainter *p)
{
    p->setRenderHint(QPainter::Antialiasing, true);
    const double inset = qMax(1.0, m_lineWidth);
    const QRectF area(0, inset, width(), qMax(0.0, height() - 2 * inset));
    if (area.width() <= 0 || area.height() <= 0) return;

    if (m_gridLines > 1) {
        p->setPen(QPen(m_grid, 1));
        for (int i = 0; i < m_gridLines; ++i) {
            const double y = std::round(area.bottom() - area.height() * i / (m_gridLines - 1)) + 0.5;
            p->drawLine(QPointF(0, y), QPointF(width(), y));
        }
    }
    int samples = 0;
    for (const auto &l : m_parsed) samples = qMax(samples, int(l.values.size()));

    for (const auto &line : m_parsed) {
        QPen pen(line.color, m_lineWidth, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin);
        p->setPen(pen);
        QPainterPath path;
        bool open = false;
        const int n = int(line.values.size());
        for (int i = 0; i < n; ++i) {
            if (!line.present[i]) { open = false; continue; }
            const QPointF pt(xOf(i, n, area.width()), area.top() + yOf(line.values[i], m_max, area.height()));
            if (!open) { path.moveTo(pt); open = true; } else { path.lineTo(pt); }
            // A lone sample between two gaps would draw nothing: give it a dot.
            const bool alone = (i == 0 || !line.present[i - 1]) && (i == n - 1 || !line.present[i + 1]);
            if (alone) { p->setBrush(line.color); p->drawEllipse(pt, m_lineWidth, m_lineWidth); p->setBrush(Qt::NoBrush); }
        }
        p->setBrush(Qt::NoBrush);
        p->drawPath(path);
    }

    if (m_hover >= 0 && samples > 0) {
        const int i = qBound(0, int(std::lround(m_hover * (samples - 1))), samples - 1);
        const double x = xOf(i, samples, area.width());
        p->setPen(QPen(m_rule, 1));
        p->drawLine(QPointF(x, 0), QPointF(x, height()));
        for (const auto &line : m_parsed) {
            if (i >= line.values.size() || !line.present[i]) continue;
            p->setPen(Qt::NoPen);
            p->setBrush(line.color);
            p->drawEllipse(QPointF(x, area.top() + yOf(line.values[i], m_max, area.height())), 3, 3);
        }
    }
}

ArcGauge::ArcGauge(QQuickItem *parent) : QQuickPaintedItem(parent) { setAntialiasing(true); }

void ArcGauge::paint(QPainter *p)
{
    p->setRenderHint(QPainter::Antialiasing, true);
    const double side = qMin(width(), height());
    const QRectF box((width() - side) / 2 + m_thickness / 2, (height() - side) / 2 + m_thickness / 2, side - m_thickness, side - m_thickness);
    if (box.width() <= 0) return;
    p->setBrush(Qt::NoBrush);
    p->setPen(QPen(m_track, m_thickness, Qt::SolidLine, Qt::FlatCap));
    p->drawEllipse(box);
    if (m_fraction <= 0) return;
    p->setPen(QPen(m_fill, m_thickness, Qt::SolidLine, Qt::RoundCap));
    // From the top, clockwise. Qt angles are in 1/16 degrees, counter-clockwise from 3 o'clock.
    p->drawArc(box, 90 * 16, -int(qMin(1.0, m_fraction) * 360 * 16));
}
