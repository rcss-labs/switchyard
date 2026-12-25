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

// What is drawn, in the order it is painted: a question stands above the rest, however short it was.
QList<LaneStrip::Box> LaneStrip::boxes() const
{
    QList<Box> out, asking;
    const double w = width(), h = height();
    const auto axis = m_axis.value<sy::TimeAxis>();
    const bool lane = m_atOnce.isEmpty() && axis.from < axis.to;
    for (const auto &value : m_atOnce) {
        const QVariantMap m = value.toMap();
        const double x = m.value("x").toDouble() * w, wide = std::max(1.0, m.value("width").toDouble() * w);
        const double unit = h / std::max(1, m_most);
        const double waiting = m.value("waiting").toInt() ? std::max(3.0, m.value("waiting").toInt() * unit) : 0;
        const double working = m.value("working").toInt() * unit;
        if (working > 0) out << Box{QStringLiteral("atOnce_working"), {x, std::max(0.0, h - waiting - working), wide, working}};
        if (waiting > 0) asking << Box{QStringLiteral("atOnce_waiting"), {x, h - waiting, wide, waiting}};
    }
    // From the top: the moments, the pieces with the waits standing out, the subagents.
    const auto place = [&](double t) { return axis.place(t) * w; };
    if (lane) {
        for (const sy::LanePiece &p : m_pieces.value<QList<sy::LanePiece>>()) {
            const bool asks = p.kind == QLatin1String("waited");
            const double x = place(p.from);
            const double wide = std::max(asks ? 3.0 : p.kind == QLatin1String("failed") ? 2.0 : 1.0, place(p.to) - x);
            const Box box{p.kind, {std::min(x, w - wide), h * (asks ? 0.31 : 0.38), wide, h * (asks ? 0.52 : 0.38)}};
            (asks ? asking : out) << box;
        }
        for (const auto &value : m_gaps) {
            const QVariantMap gap = value.toMap();
            out << Box{QStringLiteral("gap"), {gap.value("x").toDouble() * w, h * 0.38, gap.value("width").toDouble() * w, h * 0.38}};
        }
    }
    out += asking;
    for (const auto &one : axis.breaks) out << Box{QStringLiteral("break"), {one.x * w, 0, one.width * w, h}};
    if (!lane) return out;
    const double side = std::min(8.0, h * 0.2), high = std::min(12.0, h * 0.3);
    for (const sy::LaneMark &m : m_marks.value<QList<sy::LaneMark>>()) {
        const double x = place(m.at);
        if (m.kind == QLatin1String("subagent")) {
            out << Box{"mark_" + m.kind, {x, h * 0.91, std::max(3.0, (m.end ? place(m.end) : x) - x), 3}};
            continue;
        }
        // One that stands for several is a number.
        const double wide = m.count > 1 ? (m.count > 9 ? 18 : 14) : side, tall = m.count > 1 ? high : side;
        out << Box{"mark_" + m.kind, {std::clamp(x - wide / 2, 0.0, std::max(0.0, w - wide)), (high - tall) / 2, wide, tall}, m.count};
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
    const auto color = [this](const QString &name) { return m_colors.value(name).value<QColor>(); };
    painter->setPen(Qt::NoPen);
    for (const Box &box : boxes()) {
        if (box.kind == QLatin1String("gap")) {
            painter->save();
            painter->setClipRect(box.rect);
            painter->setPen(QPen(color(QStringLiteral("hatch")), 1));
            for (double x = box.rect.left() - box.rect.height(); x < box.rect.right(); x += 7)
                painter->drawLine(QPointF(x, box.rect.bottom()), QPointF(x + box.rect.height(), box.rect.top()));
            painter->restore();
        } else if (box.kind == QLatin1String("break")) {
            // What is drawn there is of no length: nothing happened in it.
            painter->fillRect(box.rect, color(QStringLiteral("card")));
            painter->fillRect(box.rect, color(QStringLiteral("fold")));
        } else if (box.kind.startsWith(QLatin1String("mark_")) && box.kind != QLatin1String("mark_subagent")) {
            const QPointF c = box.rect.center();
            const double r = box.rect.width() / 2;
            const bool bad = box.kind == QLatin1String("mark_checks_failed") || box.kind == QLatin1String("mark_circles");
            painter->setBrush(color(bad ? QStringLiteral("bad") : QStringLiteral("mark")));
            if (box.count > 1) {
                painter->drawRoundedRect(box.rect, box.rect.height() / 2, box.rect.height() / 2);
                QFont font = painter->font();
                font.setPixelSize(std::max(7, int(box.rect.height() * 0.8)));
                font.setBold(true);
                painter->setFont(font);
                painter->setPen(color(QStringLiteral("number")));
                painter->drawText(box.rect, Qt::AlignCenter, QString::number(box.count));
                painter->setPen(Qt::NoPen);
                continue;
            }
            painter->drawPolygon(QPolygonF{c + QPointF(0, -r), c + QPointF(r, 0), c + QPointF(0, r), c + QPointF(-r, 0)});
        } else {
            QString name = box.kind;
            if (name == QLatin1String("mark_subagent")) name = QStringLiteral("mark");
            else if (name == QLatin1String("atOnce_working")) name = QStringLiteral("worked");
            else if (name == QLatin1String("atOnce_waiting")) name = QStringLiteral("waited");
            const QColor fill = color(name);
            painter->fillRect(box.rect, fill.isValid() ? fill : color(QStringLiteral("other")));
        }
    }
}
