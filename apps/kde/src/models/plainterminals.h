// Terminals without an AI (docs/superpowers/specs/2026-12-28-terminals-and-places-design.md, section 2). Core does not
// know them: they are no agents, so no list, count or limit of agents has them. Only what the app keeps in its own settings:
// an id, a name and a folder, never what was typed or shown.
#pragma once

#include <QObject>
#include <QStringList>
#include <QVariantList>
#include <functional>

namespace sy {

class PlainTerminals : public QObject {
    Q_OBJECT
    /// {id, name, folder, missing, open}; `missing`: the folder is gone; `open`: a shell runs in it now.
    Q_PROPERTY(QVariantList rows READ rows NOTIFY changed)
    /// The row on screen, "" for none.
    Q_PROPERTY(QString selected READ selected NOTIFY selectedChanged)
    /// Names of the terminals whose shell runs now: what quitting would end.
    Q_PROPERTY(QStringList openNames READ openNames NOTIFY changed)
    Q_PROPERTY(QString home READ home CONSTANT)
public:
    /// `home` is where "New terminal" starts, and the name of a terminal there is "Home".
    explicit PlainTerminals(QString home, QObject *parent = nullptr);

    QVariantList rows() const;
    QString selected() const { return m_selected; }
    QStringList openNames() const;
    bool has(const QString &id) const { return find(id) >= 0; }
    QString folderOf(const QString &id) const;
    Q_INVOKABLE QString nameOf(const QString &id) const;
    QString home() const { return m_home; }

    /// A new row; the id. An empty folder is the home folder.
    Q_INVOKABLE QString add(const QString &folder = {});
    Q_INVOKABLE void rename(const QString &id, const QString &name);
    Q_INVOKABLE void remove(const QString &id);
    Q_INVOKABLE void select(const QString &id);
    Q_INVOKABLE void deselect() { select({}); }
    /// The folder of a row is gone: it goes on in the home folder.
    Q_INVOKABLE void useHome(const QString &id);
    Q_INVOKABLE bool folderMissing(const QString &id) const;
    /// The rows say again whether their folders are there.
    void recheck();
    /// The shell of the row started or ended.
    void setOpen(const QString &id, bool open);

    /// What is kept: {id, name, folder} of each row.
    QVariantList saved() const;
    /// Puts back what `saved` gave; a row without an id or a folder is not one.
    void restore(const QVariantList &saved);
    /// Called after every change of what is kept.
    std::function<void()> keep;

signals:
    void changed();
    void selectedChanged();

private:
    struct Row { QString id, name, folder; bool open = false; };
    int find(const QString &id) const;
    QString nameFor(const QString &folder) const;
    void touch(bool kept);
    QList<Row> m_rows;
    QString m_home, m_selected;
};

} // namespace sy
