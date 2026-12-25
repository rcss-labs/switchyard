// Small drawing items for the Machine screen: a line graph (also used as the little graph in a table row) and a
// round gauge. Both draw with the colours QML gives them, so they follow the Kirigami theme, and both are drawn
// at the window's device pixel ratio, so lines stay thin and sharp at scale 2.
#pragma once

#include <QColor>
#include <QPointer>
#include <QQuickPaintedItem>
#include <QVariantList>

#include "models/timeline.h"
#include "models/workerscontroller.h"

class LineGraph : public QQuickPaintedItem {
    Q_OBJECT
    /// [{color, values: [number or null]}], drawn in order; null leaves a gap.
    Q_PROPERTY(QVariantList lines READ lines WRITE setLines NOTIFY linesChanged)
    /// Value at the top of the scale. Values are drawn from 0 at the bottom.
    Q_PROPERTY(double maxValue READ maxValue WRITE setMaxValue NOTIFY maxValueChanged)
    Q_PROPERTY(QColor gridColor READ gridColor WRITE setGridColor NOTIFY styleChanged)
    Q_PROPERTY(QColor ruleColor READ ruleColor WRITE setRuleColor NOTIFY styleChanged)
    /// Where the pointer is, as a share of the width (0 to 1), or -1 for nowhere: a vertical rule and a dot per line.
    Q_PROPERTY(double hoverFraction READ hoverFraction WRITE setHoverFraction NOTIFY hoverFractionChanged)
    /// Horizontal grid lines, evenly spaced from the bottom to the top. 0 draws none.
    Q_PROPERTY(int gridLines READ gridLines WRITE setGridLines NOTIFY styleChanged)
    Q_PROPERTY(double lineWidth READ lineWidth WRITE setLineWidth NOTIFY styleChanged)
public:
    explicit LineGraph(QQuickItem *parent = nullptr);
    void paint(QPainter *painter) override;
    QVariantList lines() const { return m_lines; }
    void setLines(const QVariantList &lines);
    double maxValue() const { return m_max; }
    void setMaxValue(double max);
    QColor gridColor() const { return m_grid; }
    void setGridColor(const QColor &c) { if (c != m_grid) { m_grid = c; emit styleChanged(); update(); } }
    QColor ruleColor() const { return m_rule; }
    void setRuleColor(const QColor &c) { if (c != m_rule) { m_rule = c; emit styleChanged(); update(); } }
    double hoverFraction() const { return m_hover; }
    void setHoverFraction(double f) { if (f != m_hover) { m_hover = f; emit hoverFractionChanged(); update(); } }
    int gridLines() const { return m_gridLines; }
    void setGridLines(int n) { if (n != m_gridLines) { m_gridLines = n; emit styleChanged(); update(); } }
    double lineWidth() const { return m_lineWidth; }
    void setLineWidth(double w) { if (w != m_lineWidth) { m_lineWidth = w; emit styleChanged(); update(); } }

    /// The x of sample `i` of `count` across `width`, and the y of `value` on a scale of `max` in `height` (0 at the bottom).
    /// Public and static so the placement can be checked without a window.
    static double xOf(int i, int count, double width) { return count > 1 ? width * i / (count - 1) : width / 2; }
    static double yOf(double value, double max, double height) { return height - qBound(0.0, value / (max > 0 ? max : 1), 1.0) * height; }

signals:
    void linesChanged();
    void maxValueChanged();
    void styleChanged();
    void hoverFractionChanged();

private:
    struct Line { QColor color; QList<double> values; QList<bool> present; };
    QVariantList m_lines;
    QList<Line> m_parsed;
    double m_max = 100, m_hover = -1, m_lineWidth = 1.25;
    QColor m_grid{128, 128, 128, 60}, m_rule{128, 128, 128, 160};
    int m_gridLines = 3;
};

class ArcGauge : public QQuickPaintedItem {
    Q_OBJECT
    /// 0 to 1; a negative value draws only the track (the figure is not available).
    Q_PROPERTY(double fraction READ fraction WRITE setFraction NOTIFY changed)
    Q_PROPERTY(QColor trackColor READ trackColor WRITE setTrackColor NOTIFY changed)
    Q_PROPERTY(QColor fillColor READ fillColor WRITE setFillColor NOTIFY changed)
    Q_PROPERTY(double thickness READ thickness WRITE setThickness NOTIFY changed)
public:
    explicit ArcGauge(QQuickItem *parent = nullptr);
    void paint(QPainter *painter) override;
    double fraction() const { return m_fraction; }
    void setFraction(double f) { if (f != m_fraction) { m_fraction = f; emit changed(); update(); } }
    QColor trackColor() const { return m_track; }
    void setTrackColor(const QColor &c) { if (c != m_track) { m_track = c; emit changed(); update(); } }
    QColor fillColor() const { return m_fill; }
    void setFillColor(const QColor &c) { if (c != m_fill) { m_fill = c; emit changed(); update(); } }
    double thickness() const { return m_thickness; }
    void setThickness(double t) { if (t != m_thickness) { m_thickness = t; emit changed(); update(); } }
signals:
    void changed();
private:
    double m_fraction = -1, m_thickness = 5;
    QColor m_track{128, 128, 128, 70}, m_fill{245, 116, 0};
};

/// The lines of the workers diagram: from parent to child in right angles with small round corners, those to a
/// running box highlighted and drawn last. It covers the view and follows the controller's scale and offset.
class WorkerLines : public QQuickPaintedItem {
    Q_OBJECT
    Q_PROPERTY(sy::WorkersController *source READ source WRITE setSource NOTIFY sourceChanged)
    Q_PROPERTY(QColor color MEMBER m_color NOTIFY styleChanged)
    Q_PROPERTY(QColor runningColor MEMBER m_runningColor NOTIFY styleChanged)
public:
    explicit WorkerLines(QQuickItem *parent = nullptr);
    void paint(QPainter *painter) override;
    sy::WorkersController *source() const { return m_source; }
    void setSource(sy::WorkersController *source);
signals:
    void sourceChanged();
    void styleChanged();

private:
    QPointer<sy::WorkersController> m_source;
    QColor m_color, m_runningColor;
};

/// The state of a worker, told by a shape of its own as well as by its colour: a filled dot (a gear for a command)
/// while running, a question mark, a check, a crossed octagon, a square in a circle.
class WorkerMark : public QQuickPaintedItem {
    Q_OBJECT
    Q_PROPERTY(QString workerState MEMBER m_state NOTIFY styleChanged)
    Q_PROPERTY(QString kind MEMBER m_kind NOTIFY styleChanged)
    // One signal each: a colour that is bound to the state must not look like a change of the state.
    Q_PROPERTY(QColor color MEMBER m_color NOTIFY colorChanged)
public:
    explicit WorkerMark(QQuickItem *parent = nullptr);
    void paint(QPainter *painter) override;
signals:
    void styleChanged();
    void colorChanged();

private:
    QString m_state, m_kind;
    QColor m_color;
};

/// A lane of the timeline, or the strip of how many worked and waited, painted as one item: a day of sixty agents
/// has thousands of pieces, too many to be items.
class LaneStrip : public QQuickPaintedItem {
    Q_OBJECT
    /// QList<sy::LanePiece> and QList<sy::LaneMark>, in seconds since 1970; `axis`, a sy::TimeAxis, says where they lie.
    Q_PROPERTY(QVariant pieces MEMBER m_pieces NOTIFY drawnChanged)
    Q_PROPERTY(QVariant marks MEMBER m_marks NOTIFY drawnChanged)
    Q_PROPERTY(QVariant axis MEMBER m_axis NOTIFY drawnChanged)
    /// [{x, width}] from 0 to 1: when nothing was recorded.
    Q_PROPERTY(QVariantList gaps MEMBER m_gaps NOTIFY drawnChanged)
    /// [{x, width, working, waiting}] and the most there were: the strip instead of a lane.
    Q_PROPERTY(QVariantList atOnce MEMBER m_atOnce NOTIFY drawnChanged)
    Q_PROPERTY(int most MEMBER m_most NOTIFY drawnChanged)
    /// A colour for every kind, "hatch" for the gaps, "mark", "bad" and "number" for the marks, "card" and "fold" for the breaks.
    Q_PROPERTY(QVariantMap colors MEMBER m_colors NOTIFY drawnChanged)
public:
    explicit LaneStrip(QQuickItem *parent = nullptr);
    void paint(QPainter *painter) override;
    /// Where the first of a kind is drawn ("gap", "break", "mark_subagent", "atOnce_waiting"); empty when none is.
    Q_INVOKABLE QRectF rectOf(const QString &kind) const;
signals:
    void drawnChanged();

private:
    struct Box {
        QString kind;
        QRectF rect;
        int count = 1;
    };
    QList<Box> boxes() const;
    QVariant m_pieces, m_marks, m_axis;
    QVariantList m_gaps, m_atOnce;
    QVariantMap m_colors;
    int m_most = 1;
};
