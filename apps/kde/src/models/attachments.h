// Pictures and files for an agent (docs/superpowers/specs/2026-12-23-progress-ready-teach-files-design.md, 31). Core
// copies them; the app gives paths and, for a running agent, pastes what Core says into its terminal, without Return.
#pragma once

#include <QHash>
#include <QObject>
#include <QStringList>
#include <QVariantList>

#include "models/insightcontrollers.h" // RpcFunction

class QMimeData;

namespace sy {

class AnswerTerminals;

/// Files on this computer, or a picture without any words. A paste or drop of text is the terminal's own.
bool carriesFiles(const QMimeData *data);

/// The files chosen for one form: each with what it is, and why it cannot go when it cannot.
class AttachmentSet : public QObject {
    Q_OBJECT
    /// {path, name, info, problem}
    Q_PROPERTY(QVariantList files READ files NOTIFY changed)
    /// What is sent: the files without a problem.
    Q_PROPERTY(QStringList paths READ paths NOTIFY changed)
    /// The archives among them, when Core unpacks bundles: they go as `bundles`, outside the limits of attachments.
    Q_PROPERTY(QStringList bundlePaths READ bundlePaths NOTIFY changed)
    /// The name of a kind that is not given pictures with its first message; empty: pictures go.
    Q_PROPERTY(QString noPicturesFor READ noPicturesFor WRITE setNoPicturesFor NOTIFY changed)
public:
    using QObject::QObject;
    ~AttachmentSet() override;

    QVariantList files() const;
    QStringList paths() const;
    QStringList bundlePaths() const;
    QString noPicturesFor() const { return m_noPicturesFor; }
    void setNoPicturesFor(const QString &name)
    {
        if (m_noPicturesFor == name) return;
        m_noPicturesFor = name;
        emit changed();
    }
    void setBundlesAllowed(bool on)
    {
        if (m_bundlesAllowed == on) return;
        m_bundlesAllowed = on;
        emit changed();
    }

    Q_INVOKABLE void add(const QStringList &paths);
    /// Dropped or chosen; only files on this computer count.
    Q_INVOKABLE bool addUrls(const QList<QUrl> &urls);
    /// True when the clipboard held a picture or files, which are then taken.
    Q_INVOKABLE bool takeClipboard();
    bool take(const QMimeData *data);
    Q_INVOKABLE void remove(int index);
    Q_INVOKABLE void clear();

signals:
    void changed();

private:
    struct File {
        QString path, info;
        qint64 bytes = 0;
        bool copy = false; ///< a clipboard picture the app wrote; removed when no longer wanted
        bool tooLarge = false;
        bool picture = false;
    };
    void append(const QString &path, bool copy);
    /// Per file, why it cannot go; empty for one that can.
    QStringList problems() const;
    QList<File> m_files;
    bool m_bundlesAllowed = false;
    QString m_noPicturesFor;
};

class AttachmentsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed) // for problem() and busy()
public:
    /// `asking` says whether the agent shows a dialog, into which nothing may be pasted.
    AttachmentsController(RpcFunction rpc, std::function<bool(const QString &)> asking, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    /// Core unpacks bundles: an archive that is dropped goes there and not as an attachment.
    void setBundles(bool on, std::function<void(const QString &agent, const QString &path)> give)
    {
        m_bundling = on;
        m_bundle = std::move(give);
        emit bundlingChanged();
    }
    int revision() const { return m_revision; }
    void setTerminals(AnswerTerminals *terminals) { m_terminals = terminals; }

    /// A form's own set of files.
    Q_INVOKABLE sy::AttachmentSet *createSet() const
    {
        auto *set = new AttachmentSet;
        set->setBundlesAllowed(m_bundling);
        // A sheet makes its set when the app starts, before Core has said what it can do.
        connect(this, &AttachmentsController::bundlingChanged, set, [this, set] { set->setBundlesAllowed(m_bundling); });
        return set;
    }
    /// A drop or paste on this agent's terminal is ours when it carries files.
    bool wants(const QString &agent) const;
    void give(const QString &agent, const QMimeData *data);

    Q_INVOKABLE QString problem(const QString &agent) const { return m_problems.value(agent); }
    Q_INVOKABLE bool busy(const QString &agent) const { return m_busy.value(agent) > 0; }
    Q_INVOKABLE void dismiss(const QString &agent);

signals:
    void changed();
    void bundlingChanged();

private:
    void bump();

    RpcFunction m_rpc;
    std::function<bool(const QString &)> m_asking;
    AnswerTerminals *m_terminals = nullptr;
    bool m_supported = false, m_bundling = false;
    std::function<void(const QString &, const QString &)> m_bundle;
    int m_revision = 0;
    QHash<QString, QString> m_problems;
    QHash<QString, int> m_busy;
};

} // namespace sy
