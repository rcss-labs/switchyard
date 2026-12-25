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

WorkerLines::WorkerLines(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    setAntialiasing(true);
    connect(this, &WorkerLines::styleChanged, this, [this] { update(); });
}

void WorkerLines::setSource(sy::WorkersController *source)
{
    if (source == m_source) return;
    if (m_source) m_source->disconnect(this);
    m_source = source;
    if (m_source) {
        connect(m_source, &sy::WorkersController::layoutChanged, this, [this] { update(); });
        connect(m_source, &sy::WorkersController::viewportChanged, this, [this] { update(); });
    }
    emit sourceChanged();
    update();
}

void WorkerLines::paint(QPainter *painter)
{
    if (!m_source) return;
    const qreal scale = m_source->scale();
    const QPointF offset = m_source->offset();
    painter->setRenderHint(QPainter::Antialiasing);
    for (bool running : {false, true}) {
        QPainterPath path;
        for (const auto &line : m_source->layout().lines) {
            if (line.running != running || line.points.size() < 2) continue;
            QList<QPointF> points;
            for (const QPointF &p : line.points) points << p * scale + offset;
            path.moveTo(points.first());
            for (int i = 1; i + 1 < points.size(); ++i) {
                const QLineF in(points[i], points[i - 1]), out(points[i], points[i + 1]);
                const qreal radius = std::min({6 * scale, in.length() / 2, out.length() / 2});
                path.lineTo(in.pointAt(radius / in.length()));
                path.quadTo(points[i], out.pointAt(radius / out.length()));
            }
            path.lineTo(points.last());
        }
        painter->strokePath(path, QPen(running ? m_runningColor : m_color, (running ? 2 : 1) * std::max(scale, 0.6), Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    }
}

WorkerMark::WorkerMark(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    setAntialiasing(true);
    connect(this, &WorkerMark::styleChanged, this, [this] { update(); });
    connect(this, &WorkerMark::colorChanged, this, [this] { update(); });
}

void WorkerMark::paint(QPainter *p)
{
    // Drawn on a 12 by 12 grid.
    const qreal side = std::min(width(), height());
    p->setRenderHint(QPainter::Antialiasing);
    p->translate((width() - side) / 2, (height() - side) / 2);
    p->scale(side / 12, side / 12);
    const QPen stroke(m_color, 1.6, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin);
    p->setPen(stroke);
    p->setBrush(Qt::NoBrush);
    if (m_state == QLatin1String("running") && m_kind == QLatin1String("command")) {
        p->translate(6, 6);
        for (int i = 0; i < 8; ++i) {
            p->drawLine(QPointF(0, -3.5), QPointF(0, -5));
            p->rotate(45);
        }
        p->setPen(QPen(m_color, 2.2));
        p->drawEllipse(QPointF(0, 0), 2.8, 2.8);
    } else if (m_state == QLatin1String("running")) {
        p->setPen(Qt::NoPen);
        p->setBrush(m_color);
        p->drawEllipse(QPointF(6, 6), 4, 4);
    } else if (m_state == QLatin1String("waiting")) {
        QPainterPath mark(QPointF(3.4, 3.8));
        mark.cubicTo(3.4, 0.4, 8.8, 0.4, 8.8, 3.8);
        mark.cubicTo(8.8, 5.8, 6.1, 5.8, 6.1, 8);
        p->drawPath(mark);
        p->drawPoint(QPointF(6.1, 10.8));
    } else if (m_state == QLatin1String("done")) {
        p->drawPolyline(QPolygonF{{1.8, 6.6}, {4.7, 9.4}, {10.2, 2.8}});
    } else if (m_state == QLatin1String("failed")) {
        p->drawPolygon(QPolygonF{{3.9, 1}, {8.1, 1}, {11, 3.9}, {11, 8.1}, {8.1, 11}, {3.9, 11}, {1, 8.1}, {1, 3.9}});
        p->drawLine(QPointF(4.2, 4.2), QPointF(7.8, 7.8));
        p->drawLine(QPointF(7.8, 4.2), QPointF(4.2, 7.8));
    } else {
        p->drawEllipse(QPointF(6, 6), 5, 5);
        p->fillRect(QRectF(4, 4, 4, 4), m_color);
    }
}

LaneStrip::LaneStrip(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    connect(this, &LaneStrip::drawnChanged, this, [this] { update(); });
}

QList<LaneStrip::Box> LaneStrip::boxes() const
{
    const auto axis = m_axis.value<sy::TimeAxis>();
    const double w = width(), h = height();
    if (!(axis.from < axis.to) || w <= 0) return {};
    const auto pieces = sy::barOf(m_pieces.value<QList<sy::LanePiece>>(), axis, w);
    const auto place = [&](double t) { return axis.place(t) * w; };
    if (pieces.isEmpty() || pieces.last().to <= axis.from) return {};
    const double left = std::min(place(pieces.first().from), w - 8), right = std::max(left + 8, place(pieces.last().to));
    QList<Box> out{Box{QStringLiteral("bar"), {left, 0, right - left, h}}}, asking;
    for (const sy::LanePiece &p : pieces) {
        const bool asks = p.kind == QLatin1String("waited");
        const double end = &p == &pieces.last() ? right : place(p.to); // the last one fills the bar
        const double wide = std::max(asks ? sy::narrowestWait : 1.0, end - place(p.from));
        (asks ? asking : out) << Box{p.kind, {std::max(left, std::min(place(p.from), right - wide)), 0, wide, h}};
    }
    out += asking;
    for (const auto &one : axis.breaks) {
        if (one.holds(pieces.first().from, pieces.last().to)) continue; // an agent of a moment: the band would hide it
        const QRectF rect = QRectF(one.x * w, 0, one.width * w, h) & out.first().rect;
        if (!rect.isEmpty()) out << Box{QStringLiteral("break"), rect};
    }
    return out;
}

QRectF LaneStrip::rectOf(const QString &kind) const
{
    for (const Box &box : boxes())
        if (box.kind == kind) return box.rect;
    return {};
}

void LaneStrip::paint(QPainter *painter)
{
    const auto drawn = boxes();
    if (drawn.isEmpty()) return;
    // Each piece is cut out of the rounded bar: a clip would have rough corners.
    painter->setRenderHint(QPainter::Antialiasing);
    painter->setPen(Qt::NoPen);
    QPainterPath bar;
    bar.addRoundedRect(drawn.first().rect, 6, 6);
    for (const Box &box : drawn) {
        const QColor color = m_colors.value(box.kind).value<QColor>();
        const QColor fill = color.isValid() ? color : m_colors.value(QStringLiteral("none")).value<QColor>();
        if (box.kind == QLatin1String("bar")) {
            painter->fillPath(bar, fill);
            continue;
        }
        QPainterPath piece;
        piece.addRect(box.rect.adjusted(0, 0, 0.7, 0)); // under the next one: no seam between them
        painter->fillPath(bar.intersected(piece), fill);
    }
}
