// The reader for big logs (docs/api.md, "Logs"). It holds only the lines around those on screen, whatever the file is.
// Times are the clock as the log wrote it: formatted in UTC, never local. A log's text is plain, never markup.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QTimer>
#include <QVariantMap>

#include "models/plan.h" // PlanRows

namespace sy {

class QuestionsController;

class LogReaderController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// {name, path, host, read, state, notes, growing}; empty while no log is open.
    Q_PROPERTY(QVariantMap file READ file NOTIFY changed)
    /// The lines on screen.
    Q_PROPERTY(sy::PlanRows *lines READ lines CONSTANT)
    /// How many there are to scroll through (lines, or matches), and the number of the first on screen, from 1.
    Q_PROPERTY(double total READ total NOTIFY changed)
    Q_PROPERTY(double first READ first NOTIFY moved)
    Q_PROPERTY(bool filtered READ filtered NOTIFY changed)
    Q_PROPERTY(QString matches READ matches NOTIFY changed)
    /// What "give everything" would write, in words; empty without a filter.
    Q_PROPERTY(QString matchedSize READ matchedSize NOTIFY changed)
    /// [{total, errors, warnings, tip}], heights from 0 to 1.
    Q_PROPERTY(QVariantList bars READ bars NOTIFY changed)
    Q_PROPERTY(bool follow READ follow WRITE setFollow NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(QString said READ said NOTIFY changed)
    /// The selected lines by their place in the view; 0 when none.
    Q_PROPERTY(double selectedFrom READ selectedFrom NOTIFY selectionChanged)
    Q_PROPERTY(double selectedTo READ selectedTo NOTIFY selectionChanged)
    /// The logs that are open, [{name, current}], and what the filter controls of the shown one say.
    Q_PROPERTY(QVariantList tabs READ tabs NOTIFY changed)
    Q_PROPERTY(QString words READ words NOTIFY controlsChanged)
    Q_PROPERTY(bool pattern READ pattern NOTIFY controlsChanged)
    Q_PROPERTY(QStringList levels READ levels NOTIFY controlsChanged)
public:
    LogReaderController(RpcFunction rpc, QuestionsController *terminals, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    /// Nothing is read while nobody looks.
    void setShown(bool shown);
    void logChanged(const QJsonObject &file);
    void filterChanged(const QString &id, const QJsonObject &filter);

    QVariantMap file() const;
    PlanRows *lines() { return &m_lines; }
    double total() const;
    double first() const { return double(m_first); }
    bool filtered() const { return !m_filter.isEmpty(); }
    QString matches() const;
    QString matchedSize() const;
    QVariantList bars() const;
    bool follow() const { return m_follow; }
    void setFollow(bool on);
    QString problem() const { return m_problem; }
    QString said() const { return m_said; }
    double selectedFrom() const { return double(std::min(m_anchor, m_point)); }
    double selectedTo() const { return double(std::max(m_anchor, m_point)); }
    QVariantList tabs() const;
    QString words() const { return m_words; }
    bool pattern() const { return m_pattern; }
    QStringList levels() const { return m_levels; }

    /// How often a followed file is asked about.
    void setEvery(int ms) { m_poll.setInterval(ms); }

    Q_INVOKABLE void open(const QString &path, const QString &host = {});
    Q_INVOKABLE void close(); ///< the shown one
    Q_INVOKABLE void showTab(int index);
    Q_INVOKABLE void setVisibleLines(int count);
    Q_INVOKABLE void scrollTo(double first);
    /// By parts of a line too, as a touchpad sends them: the rest is kept.
    Q_INVOKABLE void scrollBy(double lines);
    /// Words or a pattern, the levels that are on (none is all), and the time span of the histogram.
    Q_INVOKABLE void filter(const QString &text, bool pattern, const QStringList &levels);
    Q_INVOKABLE void clearSpan();
    /// No filter at all: the search ends.
    Q_INVOKABLE void clearFilter();
    Q_INVOKABLE void keepSpan(int fromBar, int toBar);
    Q_INVOKABLE void goToBar(int bar);
    /// A line number, "14:02", "14:02:10" (of the first day) or "2026-12-23 14:02". False when it is none.
    Q_INVOKABLE bool goToTime(const QString &time);
    Q_INVOKABLE void select(double at, bool extend);
    Q_INVOKABLE void give(const QString &session, bool everything);
    Q_INVOKABLE void copySelected();

signals:
    void changed();
    void moved();
    void selectionChanged();
    void controlsChanged();
    void forgot(); ///< the lines shown are of a file that is no more
    void copyRequested(const QString &text);

private:
    void reread();
    void watch();
    void poll();
    void reopen();
    /// Puts what is held of the lines on screen there; false when not all of them are.
    bool put();
    void show();
    void fetch(bool exact = false);
    void sendFilter();
    void goTo(const QDateTime &time);
    QJsonObject buckets() const;
    void say(const QString &what);
    void dropCache();
    void move(double first);
    /// Takes what Core says of the file; a file that was read anew leaves nothing of the old one.
    void took(const QJsonObject &file);
    void bringBack();
    /// The line of the file at a place of the view; 0 when it is not held.
    qint64 lineAt(qint64 place) const;
    void copyFrom(qint64 next, qint64 to, const QStringList &had, qint64 bytes, qint64 wanted);
    /// False for news of a file older than the one known; a newer one forgets all of the old.
    bool current(const QJsonValue &generation);
    void readAnew(const QString &said);
    void dropFilter();

    /// One open log, while another is shown.
    struct Tab {
        QJsonObject file, filter, wanted;
        QString words;
        bool pattern = false, follow = false;
        QStringList levels;
        QDateTime spanFrom, spanTo;
        qint64 first = 1, anchor = 0, point = 0;
        int looked = 0;
        qint64 generation = 0;
    };
    void stash();
    void restore(const Tab &tab);
    Tab state() const; ///< of the shown one
    /// What the owner set on a log Core no longer has, put back when it is opened again.
    void keep(const Tab &tab);
    void apply(const Tab &tab);
    static QString keyOf(const QJsonObject &file);
    QHash<QString, Tab> m_kept;
    std::optional<Tab> m_after; ///< place and selection to take once the filter is there
    qint64 m_generation = 0;    ///< of the file shown; 0 when Core does not say
    QString m_readProblem;      ///< a problem a good reading takes away
    void reset();
    void announce();
    QList<Tab> m_tabs;
    int m_current = -1, m_looks = 0, m_reading = 0;
    qint64 m_place = 0; ///< where to go back to while a replaced file is read
    double m_rest = 0;

    RpcFunction m_rpc;
    QuestionsController *m_terminals;
    bool m_supported = false, m_shown = false, m_follow = false, m_fetching = false, m_stale = false;
    QJsonObject m_file, m_filter, m_wanted; ///< m_wanted: the parameters of the filter asked for
    QString m_words, m_problem, m_said;
    bool m_pattern = false;
    QStringList m_levels;
    QDateTime m_spanFrom, m_spanTo;
    qint64 m_first = 1, m_anchor = 0, m_point = 0;
    int m_visible = 30;
    int m_log = 0, m_search = 0; ///< which log and which filter an answer belongs to
    QJsonArray m_cache;          ///< the lines around those on screen
    qint64 m_cacheFirst = 0, m_cacheTotal = -1;
    PlanRows m_lines;
    QTimer m_poll;
};

} // namespace sy
