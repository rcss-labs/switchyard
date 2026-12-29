// "Search old work" (docs/superpowers/specs/2026-12-23-follow-and-search-design.md, 18): the words and filters, the
// results, and the conversation that is read. What was said is outside text.
#pragma once

#include <QAbstractListModel>
#include <QJsonObject>
#include <QObject>
#include <QTimer>
#include <QVariantList>
#include <QVariantMap>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

/// The text of spans as rich text: escaped, the searched words marked, lines kept, right to left where it reads so.
QString markedHtml(const QJsonArray &spans);

/// The messages of the conversation that is read. Pages are added at either end, so that only what is looked at is made.
class MessagesModel : public QAbstractListModel {
    Q_OBJECT
public:
    enum Role { NumberRole = Qt::UserRole + 1, KindRole, HtmlRole, RtlRole, CutRole, AtRole, FirstRole };
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;
    void reset(const QList<QJsonObject> &rows);
    void prepend(const QList<QJsonObject> &rows);
    void append(const QList<QJsonObject> &rows);
    int rowOf(int n) const;
    int firstNumber() const { return m_rows.isEmpty() ? -1 : m_rows.first().value("n").toInt(); }
    int lastNumber() const { return m_rows.isEmpty() ? -1 : m_rows.last().value("n").toInt(); }

private:
    QList<QJsonObject> m_rows;
};

/// The results. A further page is added below what is shown, so that the list keeps its place.
class HitsModel : public QAbstractListModel {
    Q_OBJECT
public:
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override { return {{Qt::UserRole + 1, "hit"}}; }
    void assign(const QVariantList &rows);

private:
    QVariantList m_rows;
};

class SearchController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(QString words READ words WRITE setWords NOTIFY queryChanged)
    Q_PROPERTY(QString project READ project WRITE setProject NOTIFY queryChanged)
    Q_PROPERTY(QString agent READ agent WRITE setAgent NOTIFY queryChanged)
    Q_PROPERTY(QString host READ host WRITE setHost NOTIFY queryChanged)
    /// Days back; 0 is any time.
    Q_PROPERTY(int days READ days WRITE setDays NOTIFY queryChanged)
    Q_PROPERTY(bool inOutput READ inOutput WRITE setInOutput NOTIFY queryChanged)
    /// {key, title, about, lines, gone, folderExists, folder, sessionId, message}
    Q_PROPERTY(QVariantList hits READ hits NOTIFY resultsChanged)
    /// Whether the hits are an answer for something.
    Q_PROPERTY(bool answered READ answered NOTIFY resultsChanged)
    Q_PROPERTY(bool more READ more NOTIFY resultsChanged)
    Q_PROPERTY(QString notSearched READ notSearched NOTIFY resultsChanged)
    Q_PROPERTY(bool searching READ searching NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(QStringList projects READ projects NOTIFY statusChanged)
    Q_PROPERTY(bool indexing READ indexing NOTIFY statusChanged)
    Q_PROPERTY(double progress READ progress NOTIFY statusChanged)
    Q_PROPERTY(QString indexLine READ indexLine NOTIFY statusChanged)
    /// {open, key, title, about, gone, folderExists, folder, sessionId, earlier, later}
    Q_PROPERTY(QVariantMap conversation READ conversation NOTIFY conversationChanged)
    Q_PROPERTY(sy::MessagesModel *messages READ messages CONSTANT)
    /// `hits` as a model, role "hit".
    Q_PROPERTY(sy::HitsModel *results READ results CONSTANT)
    /// The message that is the current match, and which one of how many it is (0: none).
    Q_PROPERTY(int current READ current NOTIFY matchChanged)
    Q_PROPERTY(int match READ match NOTIFY matchChanged)
    Q_PROPERTY(int matchCount READ matchCount NOTIFY matchChanged)
    Q_PROPERTY(bool continuing READ continuing NOTIFY changed)
public:
    explicit SearchController(RpcFunction rpc, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    void setPauseMs(int ms) { m_pause.setInterval(ms); }
    QString words() const { return m_words; }
    void setWords(const QString &words) { set(m_words, words); }
    QString project() const { return m_project; }
    void setProject(const QString &project) { set(m_project, project); }
    QString agent() const { return m_agent; }
    void setAgent(const QString &agent) { set(m_agent, agent); }
    QString host() const { return m_host; }
    void setHost(const QString &host) { set(m_host, host); }
    int days() const { return m_days; }
    void setDays(int days) { set(m_days, days); }
    bool inOutput() const { return m_inOutput; }
    void setInOutput(bool on) { set(m_inOutput, on); }

    QVariantList hits() const;
    bool answered() const { return m_answered; }
    bool more() const { return m_more; }
    QString notSearched() const { return m_notSearched; }
    bool searching() const { return m_searching; }
    QString problem() const { return m_problem; }
    QStringList projects() const { return m_projects; }
    bool indexing() const { return m_status.value("indexing").toBool(); }
    double progress() const;
    QString indexLine() const;
    QVariantMap conversation() const;
    MessagesModel *messages() { return &m_messages; }
    HitsModel *results() { return &m_results; }
    int current() const { return m_match >= 0 && m_match < m_matches.size() ? m_matches[m_match] : -1; }
    int match() const { return m_match + 1; }
    int matchCount() const { return int(m_matches.size()); }
    bool continuing() const { return m_continuing; }

    /// Whether the list of results is on screen.
    Q_INVOKABLE void setListShown(bool shown);
    Q_INVOKABLE void moreResults();
    /// Opens a conversation at a message.
    Q_INVOKABLE void read(const QString &key, int at);
    Q_INVOKABLE void closeConversation();
    /// Next (1) or previous (-1) message with a searched word.
    Q_INVOKABLE void step(int by);
    Q_INVOKABLE void earlier();
    Q_INVOKABLE void later();
    Q_INVOKABLE void continueFrom(const QString &key, const QString &folder = {});
    Q_INVOKABLE void loadStatus();
    Q_INVOKABLE void rebuild();
    /// `search_index_changed`.
    void indexChanged(const QJsonObject &status);

signals:
    void changed();
    void queryChanged();
    void resultsChanged();
    void statusChanged();
    void conversationChanged();
    void matchChanged();
    /// Show this message.
    void scrollTo(int row);

private:
    template<class T> void set(T &field, const T &value)
    {
        if (field == value) return;
        field = value;
        queryChanged_();
    }
    void queryChanged_();
    void run(int offset);
    void takeStatus(const QJsonObject &status);
    QJsonObject conversationQuery(const QString &key) const;
    void page(bool before);
    void rerun();

    RpcFunction m_rpc;
    QTimer m_pause;
    bool m_supported = false, m_inOutput = false, m_answered = false, m_more = false, m_searching = false, m_continuing = false, m_paging = false;
    int m_days = 0, m_asked = 0, m_opened = 0, m_match = -1;
    QString m_words, m_project, m_agent, m_host, m_problem, m_notSearched;
    QList<QJsonObject> m_hits;
    QStringList m_projects;
    QJsonObject m_status, m_view;
    QList<int> m_matches;
    MessagesModel m_messages;
    HitsModel m_results;
    bool m_listShown = false, m_stale = false;
    /// The index has been read whole once: what is added after that does not search again.
    bool m_filled = false;
    bool m_jumping = false; // a conversation is being read
    int m_onScreen = -1;    // the match that is on screen
};

} // namespace sy
