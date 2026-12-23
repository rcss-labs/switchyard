// Templates for new agents (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md, section 12;
// docs/api.md "Templates"). A template is kept as Core sends it: name, color, agent, host, workspace, repo_path,
// base_branch, branch_pattern, first_prompt, remote_control. Blanks are {name} in the template's own text.
#pragma once

#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QStringList>
#include <QUrl>
#include <QVariantList>
#include <QVariantMap>

#include "insightcontrollers.h"

namespace sy {

/// The blanks of a template's text, each once, in the order they first appear.
QStringList blanksIn(const QString &text);
/// Fills in one pass, so braces in a value are no blanks. A blank with no value stays as it is written.
QString fillBlanks(const QString &text, const QVariantMap &values);
/// The text cut at its blanks: {kind: "text", "filled" or "blank", text}.
QVariantList blankParts(const QString &text, const QVariantMap &values);
/// What a ticket fills by itself. `item` is the map of an Inbox item.
QVariantMap itemValues(const QVariantMap &item);
/// The branch of a pattern, made of what git takes; empty when nothing comes of it.
QString branchFrom(const QString &pattern, const QVariantMap &values);

class TemplatesController : public QObject {
    Q_OBJECT
    Q_PROPERTY(QVariantList list READ list NOTIFY changed)
    /// False with a Core from before templates: then nothing of them is offered.
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// What Settings lists: the saved ones, then the new ones: {key, name, color, agent, workspace, repo_path, unsaved}.
    Q_PROPERTY(QVariantList rows READ rows NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(QString report READ report NOTIFY changed)
    /// The name of the one just deleted, while it can be put back.
    Q_PROPERTY(QString deletedName READ deletedName NOTIFY changed)
    Q_PROPERTY(QString selection READ selection WRITE select NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed)
public:
    explicit TemplatesController(RpcFunction rpc, QObject *parent = nullptr);

    QVariantList list() const;
    bool supported() const { return m_supported; }
    QVariantList rows() const;
    QString problem() const { return m_problem; }
    QString report() const { return m_report; }
    QString deletedName() const { return m_gone.isEmpty() ? QString() : m_gone.last().first.value("name").toString(); }
    bool hasUnsaved() const { return !m_drafts.isEmpty(); }
    QString selection() const { return m_selection; }
    Q_INVOKABLE void select(const QString &key);
    int revision() const { return m_revision; }

    void reload();

    /// The draft of a row, else what is saved.
    Q_INVOKABLE QVariantMap get(const QString &key) const;
    /// As it is saved: what a start uses, whatever is being written in Settings.
    Q_INVOKABLE QVariantMap stored(const QString &key) const;
    Q_INVOKABLE bool isUnsaved(const QString &key) const { return m_drafts.contains(key); }
    /// One field of a row; an empty value of an optional one takes it away.
    Q_INVOKABLE void edit(const QString &key, const QString &field, const QVariant &value);
    /// A new one, to be written and saved; returns its key.
    Q_INVOKABLE QString add(const QVariantMap &values = {});
    Q_INVOKABLE void revert(const QString &key);
    Q_INVOKABLE void save(const QString &key);
    Q_INVOKABLE void duplicate(const QString &key);
    Q_INVOKABLE void remove(const QString &key);
    Q_INVOKABLE void undoDelete();
    /// Of the saved ones: the row `from` goes to `to`.
    Q_INVOKABLE void move(int from, int to);
    Q_INVOKABLE void importFile(const QUrl &file);
    Q_INVOKABLE void exportFile(const QUrl &file);
    /// "Save as template" of an agent: `proposed` follows.
    Q_INVOKABLE void fromSession(const QString &sessionId);
    Q_INVOKABLE void dismissReport() { m_report.clear(); bump(); }

    /// What one use of a template asks and says. `item` is empty for an agent with no ticket; `typed` what the owner
    /// wrote per blank. {blanks, message, branch, complete, html}
    Q_INVOKABLE QVariantMap use(const QVariantMap &values, const QVariantMap &item, const QVariantMap &typed, bool html = true) const;
    /// The same with made-up ticket values, for the editor: {blanks, html}.
    Q_INVOKABLE QVariantMap preview(const QString &text) const;

signals:
    void changed();
    void proposed(const QVariantMap &values);
    /// A row was saved under this key.
    void saved(const QString &key);

private:
    void bump() { ++m_revision; emit changed(); }
    int indexOf(const QString &id) const;
    void put(const QJsonObject &saved);
    void write(const QJsonObject &values, std::function<void(const QJsonObject &)> done);
    void sort(const QStringList &ids);
    /// Core's list as it is now; what was edited here is moved onto it.
    void take(const QList<QJsonObject> &list);

    RpcFunction m_rpc;
    QList<QJsonObject> m_list;
    QHash<QString, QJsonObject> m_drafts;
    QStringList m_new;
    QSet<QString> m_saving;
    /// The deletes of this visit, the last one at the end: the template and the order it was in.
    QList<std::pair<QJsonObject, QStringList>> m_gone;
    QString m_problem, m_report, m_selection;
    bool m_supported = false;
    /// `m_changes` counts what was changed from here, so that a list asked before a change is asked again.
    int m_made = 0, m_asked = 0, m_changes = 0, m_revision = 0;
};

} // namespace sy
