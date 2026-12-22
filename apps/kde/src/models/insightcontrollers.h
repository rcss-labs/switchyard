// The state behind the Usage screen, the Machine screen and the editor of the AI tools' files. They talk to
// Core through an `RpcFunction` (the app passes AppController::callRpc, tests pass a stub), and expose plain
// properties for QML. A Core without the method (-32601) is a plain message, never an error dump.
#pragma once
#include <algorithm>

#include <QObject>
#include <QTimer>
#include <QVariantList>
#include <QVariantMap>
#include <functional>
#include <memory>
#include <vector>

#include "client/coreclient.h"
#include "models/insight.h"
#include "models/rowsmodel.h"

namespace sy {

using RpcFunction = std::function<void(const QString &method, const QJsonObject &params, std::function<void(const RpcResult &)> done)>;
/// What the machine screen needs to know about an agent.
using AgentLookup = std::function<std::optional<Session>(const QString &id)>;

class UsageController : public QObject {
    Q_OBJECT
    Q_PROPERTY(int days READ days WRITE setDays NOTIFY daysChanged)
    Q_PROPERTY(QString metric READ metric WRITE setMetric NOTIFY viewChanged)       // "cost" or "tokens"
    Q_PROPERTY(QString dimension READ dimension WRITE setDimension NOTIFY viewChanged) // session, agent, model, repository
    Q_PROPERTY(QString state READ state NOTIFY stateChanged)  // loading, ready, empty, unsupported, error
    Q_PROPERTY(QString error READ error NOTIFY stateChanged)
    Q_PROPERTY(QVariantList figures READ figures NOTIFY reportChanged) // [{label, value, note}]
    Q_PROPERTY(QVariantList chart READ chart NOTIFY reportChanged)     // one entry per day
    Q_PROPERTY(QVariantList chartTicks READ chartTicks NOTIFY reportChanged)
    Q_PROPERTY(QVariantList legend READ legend NOTIFY reportChanged)   // [{agent, label, value}] totals of the period
    Q_PROPERTY(QVariantList groups READ groups NOTIFY reportChanged)
    Q_PROPERTY(QVariantList facts READ facts NOTIFY reportChanged)
    Q_PROPERTY(QStringList notes READ notes NOTIFY reportChanged)
    Q_PROPERTY(QString chartMessage READ chartMessage NOTIFY reportChanged)   // why there is no chart, or empty
    Q_PROPERTY(QString groupsMessage READ groupsMessage NOTIFY reportChanged) // why nobody is ranked, or empty
    Q_PROPERTY(QString summary READ summary NOTIFY reportChanged)       // the chart in words, for screen readers
    Q_PROPERTY(sy::RowsModel *rows READ rows CONSTANT)
    Q_PROPERTY(bool splitByModel READ splitByModel WRITE setSplitByModel NOTIFY viewChanged)  // the chart: by model or by tool
    Q_PROPERTY(bool showModels READ showModels NOTIFY reportChanged)   // by model, and some entry names a model
    Q_PROPERTY(sy::RowsModel *modelRows READ modelRows CONSTANT)       // the Models table
    Q_PROPERTY(QString selectedModel READ selectedModel WRITE setSelectedModel NOTIFY reportChanged)
    Q_PROPERTY(QVariantMap modelDetail READ modelDetail NOTIFY reportChanged)
    Q_PROPERTY(QVariantList costFacts READ costFacts NOTIFY reportChanged) // cost per pull request, per hour worked, ...
public:
    explicit UsageController(RpcFunction rpc, QObject *parent = nullptr);
    int days() const { return m_days; }
    void setDays(int days);
    QString metric() const { return m_metric == UsageMetric::Cost ? QStringLiteral("cost") : QStringLiteral("tokens"); }
    void setMetric(const QString &metric);
    QString dimension() const;
    void setDimension(const QString &dimension);
    QString state() const { return m_state; }
    QString error() const { return m_error; }
    QVariantList figures() const { return m_figures; }
    QVariantList chart() const { return m_chart; }
    QVariantList chartTicks() const { return m_ticks; }
    QVariantList legend() const { return m_legend; }
    QVariantList groups() const { return m_groups; }
    QVariantList facts() const { return m_facts; }
    QStringList notes() const { return m_notes; }
    QString chartMessage() const { return m_chartMessage; }
    QString groupsMessage() const { return m_groupsMessage; }
    QString summary() const { return m_summary; }
    RowsModel *rows() { return &m_rows; }
    bool splitByModel() const { return m_splitByModel; }
    void setSplitByModel(bool on);
    // Only entries that name no model (an older Core): there is nothing to split by, and the tools are drawn instead.
    bool showModels() const { return m_splitByModel && std::any_of(m_models.models.cbegin(), m_models.models.cend(), [](const ModelUsage &m) { return m.name != notAvailable(); }); }
    RowsModel *modelRows() { return &m_modelRows; }
    QString selectedModel() const { return m_selectedModel; }
    void setSelectedModel(const QString &name);
    QVariantMap modelDetail() const { return m_modelDetail; }
    QVariantList costFacts() const { return m_costFacts; }
    Q_INVOKABLE void refresh();
    /// Figures of one day for the hover read-out: {label, claude, codex, other, total}, and "m:<model>" for each model, as text.
    Q_INVOKABLE QVariantMap dayInfo(int index) const;

signals:
    void daysChanged();
    void viewChanged();
    void stateChanged();
    void reportChanged();

private:
    void rebuild();
    void rebuildModels();
    QString valueText(std::optional<double> v) const { return m_metric == UsageMetric::Cost ? formatCost(v) : formatCount(v); }
    /// A figure with what is known of it: "Not available" when nothing is, "at least ..." when part is (cost only).
    QString sumText(const Sum &sum, bool metricKnown) const
    {
        if (!metricKnown || !sum.isKnown()) return notAvailable();
        const QString text = valueText(sum.value);
        return m_metric == UsageMetric::Cost && sum.isLowerBound() ? QStringLiteral("at least ") + text : text;
    }
    RpcFunction m_rpc;
    int m_days = 30, m_generation = 0;
    UsageMetric m_metric = UsageMetric::Cost;
    UsageDimension m_dimension = UsageDimension::Session;
    QString m_state = QStringLiteral("loading"), m_error, m_summary;
    std::optional<UsageHistory> m_history;
    UsageReport m_report;
    // The time just before the one shown, for the comparison only: asked for separately, so that no other figure
    // (worked and waited time count only inside what Core was asked for) depends on it.
    std::optional<UsageHistory> m_earlierHistory;
    QList<UsageEntry> m_earlier;
    int m_historyGeneration = -1;
    void applyEarlier();
    bool m_splitByModel = true;
    ModelReport m_models;
    QString m_selectedModel;
    QVariantMap m_modelDetail;
    QVariantList m_costFacts;
    RowsModel m_modelRows;
    QVariantList m_figures, m_chart, m_ticks, m_legend, m_groups, m_facts;
    QStringList m_notes;
    QString m_chartMessage, m_groupsMessage;
    RowsModel m_rows;
};

class MachineController : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString period READ period WRITE setPeriod NOTIFY periodChanged) // "hour" or "day"
    Q_PROPERTY(QString state READ state NOTIFY stateChanged) // loading, collecting, ready, unsupported, error
    Q_PROPERTY(QString error READ error NOTIFY stateChanged)
    Q_PROPERTY(bool active READ active WRITE setActive NOTIFY activeChanged)
    Q_PROPERTY(int pollIntervalMs READ pollIntervalMs)
    Q_PROPERTY(QVariantList graphs READ graphs NOTIFY statusChanged)
    Q_PROPERTY(QString selectedId READ selectedId WRITE select NOTIFY selectedChanged)
    Q_PROPERTY(QString selectedName READ selectedName NOTIFY statusChanged)
    Q_PROPERTY(QString effect READ effect NOTIFY statusChanged)
    Q_PROPERTY(QVariantList gauges READ gauges NOTIFY statusChanged)
    Q_PROPERTY(QVariantList processes READ processes NOTIFY statusChanged)
    Q_PROPERTY(QString processSummary READ processSummary NOTIFY statusChanged)
    Q_PROPERTY(QVariantList today READ today NOTIFY statusChanged)
    Q_PROPERTY(bool hasToday READ hasToday NOTIFY statusChanged)
    Q_PROPERTY(sy::RowsModel *sessions READ sessions CONSTANT)
    // Docker (absent from an older Core). Nothing is shown unless Docker is running or there is something to say about it.
    Q_PROPERTY(QString dockerState READ dockerState NOTIFY statusChanged) // none, running, not_running, no_access
    Q_PROPERTY(QString containersMessage READ containersMessage NOTIFY statusChanged)
    Q_PROPERTY(QString containerFilter READ containerFilter WRITE setContainerFilter NOTIFY statusChanged) // all, agents, others
    Q_PROPERTY(QString containerSummary READ containerSummary NOTIFY statusChanged)
    Q_PROPERTY(QVariantList containerGroups READ containerGroups NOTIFY statusChanged) // [{title, summary, sessionId}]
    Q_PROPERTY(sy::RowsModel *containerHeader READ containerHeader CONSTANT) // no rows: the column titles of the groups
    Q_PROPERTY(QVariantList dockerFacts READ dockerFacts NOTIFY statusChanged)
    Q_PROPERTY(QString dockerEngine READ dockerEngine NOTIFY statusChanged)
    Q_PROPERTY(QVariantList agentContainers READ agentContainers NOTIFY statusChanged) // of the chosen agent
    Q_PROPERTY(QString selectedContainerId READ selectedContainerId NOTIFY selectedContainerChanged)
    Q_PROPERTY(QVariantMap containerDetail READ containerDetail NOTIFY statusChanged)
public:
    explicit MachineController(RpcFunction rpc, AgentLookup lookup, QObject *parent = nullptr);
    QString period() const { return m_period; }
    void setPeriod(const QString &period);
    QString state() const { return m_state; }
    QString error() const { return m_error; }
    bool active() const { return m_active; }
    /// True while the screen is on show: asks at once, then every `pollIntervalMs` (10 s), and stops when false.
    void setActive(bool active);
    void setPollInterval(int ms) { m_timer.setInterval(ms); }
    int pollIntervalMs() const { return m_timer.interval(); }
    QVariantList graphs() const { return m_graphs; }
    QString selectedId() const { return m_selected; }
    void select(const QString &id);
    QString selectedName() const { return m_selectedName; }
    QString effect() const { return m_effect; }
    QVariantList gauges() const { return m_gauges; }
    QVariantList processes() const { return m_processes; }
    QString processSummary() const { return m_processSummary; }
    QVariantList today() const { return m_today; }
    bool hasToday() const { return !m_today.isEmpty(); }
    RowsModel *sessions() { return &m_sessions; }
    QString dockerState() const { return m_dockerState; }
    QString containersMessage() const { return m_containersMessage; }
    QString containerFilter() const;
    void setContainerFilter(const QString &filter);
    QString containerSummary() const { return m_containerSummary; }
    QVariantList containerGroups() const { return m_containerGroups; }
    RowsModel *containerHeader() { return &m_containerHeader; }
    /// The rows of group `index` of `containerGroups`; the models are reused from one answer to the next.
    Q_INVOKABLE sy::RowsModel *containerGroupModel(int index);
    QVariantList dockerFacts() const { return m_dockerFacts; }
    QString dockerEngine() const { return m_dockerEngine; }
    QVariantList agentContainers() const { return m_agentContainers; }
    QString selectedContainerId() const { return m_selectedContainer; }
    QVariantMap containerDetail() const { return m_containerDetail; }
    /// Chooses a running container (and its agent). A container that is not running cannot be chosen.
    Q_INVOKABLE void selectContainer(const QString &id);
    Q_INVOKABLE void refresh();
    /// The values under the pointer at `fraction` (0 to 1) across graph `graph`: {index, time, items:[{key, label, text}]}.
    Q_INVOKABLE QVariantMap hover(int graph, double fraction) const;

signals:
    void periodChanged();
    void stateChanged();
    void activeChanged();
    void statusChanged();
    void selectedChanged();
    void selectedContainerChanged();

private:
    void rebuild();
    void rebuildContainers(const MachineStatus &status, const QDateTime &now);
    void poll();
    RpcFunction m_rpc;
    AgentLookup m_lookup;
    QString m_period = QStringLiteral("hour"), m_state = QStringLiteral("loading"), m_error, m_selected, m_selectedName, m_effect, m_processSummary;
    bool m_active = false;
    int m_generation = 0;
    QTimer m_timer;
    std::optional<MachineStatus> m_status;
    QVariantList m_graphs, m_gauges, m_processes, m_today;
    QList<MachineGraph> m_graphData;
    RowsModel m_sessions;
    QString m_dockerState = QStringLiteral("none"), m_containersMessage, m_containerSummary, m_dockerEngine, m_selectedContainer;
    ContainerFilter m_filter = ContainerFilter::All;
    QVariantList m_containerGroups, m_dockerFacts, m_agentContainers;
    QVariantMap m_containerDetail;
    RowsModel m_containerHeader;
    std::vector<RowsModel *> m_groupModels; // children of this controller
    QList<MachineContainer> m_containers;
};

/// The global files of Claude Code and Codex: the list, the open file's text, and what has not been saved.
class ToolFilesController : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString state READ state NOTIFY stateChanged) // loading, ready, unsupported, error
    Q_PROPERTY(QString error READ error NOTIFY stateChanged)
    Q_PROPERTY(QVariantList files READ files NOTIFY filesChanged) // [{id, group, name, path, agent, agentLabel, exists, problem, unsaved}]
    Q_PROPERTY(QString selectedId READ selectedId NOTIFY selectedChanged)
    Q_PROPERTY(QVariantMap selected READ selected NOTIFY selectedChanged)
    Q_PROPERTY(QString text READ text WRITE setText NOTIFY textChanged)
    Q_PROPERTY(bool dirty READ dirty NOTIFY textChanged)
    Q_PROPERTY(bool editable READ editable NOTIFY selectedChanged)
    Q_PROPERTY(bool loadingFile READ loadingFile NOTIFY selectedChanged)
    Q_PROPERTY(bool saving READ saving NOTIFY savingChanged)
    Q_PROPERTY(bool conflict READ conflict NOTIFY messageChanged)
    Q_PROPERTY(QString saveError READ saveError NOTIFY messageChanged)
    Q_PROPERTY(QString savedMessage READ savedMessage NOTIFY messageChanged)
    Q_PROPERTY(QString pendingSelect READ pendingSelect NOTIFY pendingChanged)
    Q_PROPERTY(QString dirtyName READ dirtyName NOTIFY textChanged)
    Q_PROPERTY(QString viewText READ viewText NOTIFY textChanged) // `text` as a text editor shows it
    Q_PROPERTY(QString goneNotice READ goneNotice NOTIFY messageChanged) // the open file left the list while it had unsaved edits
public:
    explicit ToolFilesController(RpcFunction rpc, QObject *parent = nullptr);
    QString state() const { return m_state; }
    QString error() const { return m_error; }
    QVariantList files() const;
    QString selectedId() const { return m_selectedId; }
    QVariantMap selected() const;
    QString text() const { return m_text; }
    void setText(const QString &text);
    /// `text` the way an editor shows it: one kind of line end and ordinary spaces. Never written back as it is.
    QString viewText() const;
    /// The editor's text changed. Applies only what the owner edited to `text`, so line ends and non-breaking
    /// spaces that the editor does not keep stay as they were in the file.
    Q_INVOKABLE void editFromView(const QString &viewText);
    QString goneNotice() const { return m_gone ? QStringLiteral("This file is not in the list any more, so it was probably deleted or renamed. Your unsaved text is still here.") : QString(); }
    bool dirty() const { return m_loaded && m_text != m_savedText; }
    bool editable() const { return m_loaded && m_current.file.problem.isEmpty(); }
    bool loadingFile() const { return m_loading; }
    bool saving() const { return m_saving; }
    bool conflict() const { return m_conflict; }
    QString saveError() const { return m_saveError; }
    QString savedMessage() const { return m_savedMessage; }
    QString pendingSelect() const { return m_pending; }
    QString dirtyName() const { return dirty() ? m_current.file.name : QString(); }

    Q_INVOKABLE void refresh();
    /// Opens a file. With unsaved edits it opens nothing and sets `pendingSelect`; the screen then asks.
    Q_INVOKABLE void requestSelect(const QString &id);
    /// Answer to the question: "save", "discard" or "cancel". Save moves on only when the save worked.
    Q_INVOKABLE void resolvePending(const QString &action);
    Q_INVOKABLE void save();
    Q_INVOKABLE void revert();
    /// After a conflict: replaces the text with what is on disk now.
    Q_INVOKABLE void reload();
    /// After a conflict: dismisses the message and keeps the edit (a later save is checked again).
    Q_INVOKABLE void keepEditing();

signals:
    void stateChanged();
    void filesChanged();
    void selectedChanged();
    void textChanged();
    void savingChanged();
    void messageChanged();
    void pendingChanged();
    void saveFinished(bool ok);

private:
    void open(const QString &id);
    void setState(const QString &state, const QString &error = {});
    RpcFunction m_rpc;
    bool m_gone = false;
    QString m_state = QStringLiteral("loading"), m_error, m_selectedId, m_text, m_savedText, m_saveError, m_savedMessage, m_pending;
    QList<ToolFile> m_files;
    ToolFileContent m_current;
    bool m_loaded = false, m_loading = false, m_saving = false, m_conflict = false;
    int m_generation = 0;
};

} // namespace sy
