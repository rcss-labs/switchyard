#include "models/attachments.h"
#include "models/instruments.h" // which names are bundles

#include <QClipboard>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QImageReader>
#include <QJsonArray>
#include <QJsonObject>
#include <QMimeData>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <QUrl>
#include <memory>

#include "client/wire.h"
#include "models/question.h" // pasteInput
#include "models/questionscontroller.h" // AnswerTerminals

namespace sy {

namespace {
constexpr int kFiles = 20;
constexpr qint64 kFileBytes = 25LL * 1024 * 1024, kAgentBytes = 200LL * 1024 * 1024;

QStringList localFiles(const QList<QUrl> &urls)
{
    QStringList out;
    for (const QUrl &url : urls)
        if (url.isLocalFile() && QFileInfo(url.toLocalFile()).isFile()) out << url.toLocalFile();
    return out;
}

/// Writes a clipboard picture as PNG into the app's own cache folder; the folder goes when the app ends.
QString writePicture(const QImage &picture)
{
    static std::unique_ptr<QTemporaryDir> folder;
    static int number = 0;
    if (!folder || !folder->isValid()) {
        const QString cache = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
        QDir().mkpath(cache);
        folder = std::make_unique<QTemporaryDir>(cache + QStringLiteral("/pasted-XXXXXX"));
    }
    const QString path = folder->filePath(QStringLiteral("pasted-%1.png").arg(++number));
    return !picture.isNull() && picture.save(path, "PNG") ? path : QString();
}

/// "390 x 844", "212 lines" or the size.
QString describe(const QString &path, qint64 bytes)
{
    const QSize size = QImageReader(path).size();
    if (size.isValid()) return QStringLiteral("%1 \u00d7 %2").arg(size.width()).arg(size.height());
    QFile file(path);
    if (bytes <= kFileBytes && file.open(QIODevice::ReadOnly)) {
        const QByteArray content = file.readAll();
        if (!content.isEmpty() && !content.contains('\0') && content.isValidUtf8()) {
            const qsizetype lines = content.count('\n') + (content.endsWith('\n') ? 0 : 1);
            return lines == 1 ? QStringLiteral("1 line") : QStringLiteral("%1 lines").arg(lines);
        }
    }
    if (bytes < 1024) return QStringLiteral("%1 bytes").arg(bytes);
    if (bytes < 1024 * 1024) return QStringLiteral("%1 KB").arg((bytes + 512) / 1024);
    return QStringLiteral("%1 MB").arg(double(bytes) / (1024 * 1024), 0, 'f', 1);
}
}

bool carriesFiles(const QMimeData *data)
{
    if (!data) return false;
    const QList<QUrl> urls = data->urls();
    // With a folder among them the whole drop or paste stays with whoever had it before.
    if (std::any_of(urls.begin(), urls.end(), [](const QUrl &url) { return url.isLocalFile(); }))
        return localFiles(urls).size() == urls.size();
    return data->hasImage() && !data->hasText();
}

AttachmentSet::~AttachmentSet()
{
    for (const File &f : std::as_const(m_files))
        if (f.copy) QFile::remove(f.path);
}

void AttachmentSet::append(const QString &path, bool copy)
{
    const QFileInfo info(path);
    if (!info.isFile()) return;
    for (const File &f : std::as_const(m_files))
        if (f.path == info.absoluteFilePath()) return;
    m_files << File{info.absoluteFilePath(), describe(info.absoluteFilePath(), info.size()), info.size(), copy, info.size() > kFileBytes,
                    QImageReader(info.absoluteFilePath()).size().isValid()};
}

void AttachmentSet::add(const QStringList &paths)
{
    for (const QString &path : paths) append(path, false);
    emit changed();
}

bool AttachmentSet::addUrls(const QList<QUrl> &urls)
{
    const qsizetype before = m_files.size();
    add(localFiles(urls));
    return m_files.size() > before;
}

bool AttachmentSet::takeClipboard() { return take(QGuiApplication::clipboard()->mimeData()); }

bool AttachmentSet::take(const QMimeData *data)
{
    if (!carriesFiles(data)) return false;
    const QStringList files = localFiles(data->urls());
    if (!files.isEmpty()) {
        add(files);
        return true;
    }
    const QString path = writePicture(qvariant_cast<QImage>(data->imageData()));
    if (path.isEmpty()) return false;
    append(path, true);
    emit changed();
    return true;
}

void AttachmentSet::remove(int index)
{
    if (index < 0 || index >= m_files.size()) return;
    const File f = m_files.takeAt(index);
    if (f.copy) QFile::remove(f.path);
    emit changed();
}

void AttachmentSet::clear()
{
    while (!m_files.isEmpty()) remove(0);
}

QStringList AttachmentSet::problems() const
{
    QStringList out;
    int count = 0;
    qint64 total = 0;
    for (const File &f : m_files) {
        QString problem;
        if (m_bundlesAllowed && BundlesController::isBundle(f.path)) problem.clear(); // outside the limits of attachments
        else if (f.picture && !m_noPicturesFor.isEmpty()) problem = QStringLiteral("Pictures are not passed to %1").arg(m_noPicturesFor);
        else if (f.tooLarge) problem = QStringLiteral("Too large: 25 MB a file");
        else if (count == kFiles) problem = QStringLiteral("Only 20 files go with one message");
        else if (total + f.bytes > kAgentBytes) problem = QStringLiteral("More than 200 MB for one agent");
        else ++count, total += f.bytes;
        out << problem;
    }
    return out;
}

QVariantList AttachmentSet::files() const
{
    const QStringList why = problems();
    QVariantList out;
    for (int i = 0; i < m_files.size(); ++i) {
        const File &f = m_files.at(i);
        out << QVariantMap{{"path", f.path}, {"name", QFileInfo(f.path).fileName().simplified()}, {"info", f.info}, {"problem", why.at(i)}};
    }
    return out;
}

QStringList AttachmentSet::paths() const
{
    const QStringList why = problems();
    QStringList out;
    for (int i = 0; i < m_files.size(); ++i)
        if (why.at(i).isEmpty() && !(m_bundlesAllowed && BundlesController::isBundle(m_files.at(i).path))) out << m_files.at(i).path;
    return out;
}

QStringList AttachmentSet::bundlePaths() const
{
    QStringList out;
    for (const File &f : m_files)
        if (m_bundlesAllowed && BundlesController::isBundle(f.path)) out << f.path;
    return out;
}

AttachmentsController::AttachmentsController(RpcFunction rpc, std::function<bool(const QString &)> asking, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_asking(std::move(asking)) {}

void AttachmentsController::bump()
{
    ++m_revision;
    emit changed();
}

void AttachmentsController::setSupported(bool on)
{
    m_supported = on;
    bump();
}

bool AttachmentsController::wants(const QString &agent) const
{
    return m_supported && m_terminals && m_terminals->typable(agent) != 0;
}

void AttachmentsController::dismiss(const QString &agent)
{
    if (m_problems.remove(agent)) bump();
}

void AttachmentsController::give(const QString &agent, const QMimeData *data)
{
    if (!wants(agent) || !carriesFiles(data)) return;
    QStringList paths = localFiles(data->urls());
    QString copy;
    if (paths.isEmpty()) {
        copy = writePicture(qvariant_cast<QImage>(data->imageData()));
        if (copy.isEmpty()) return;
        paths << copy;
    }
    if (m_bundling) {
        // Archives are unpacked by Core; the rest goes as before.
        for (qsizetype i = paths.size() - 1; i >= 0; --i) {
            if (!BundlesController::isBundle(paths.at(i))) continue;
            m_bundle(agent, paths.takeAt(i));
        }
        if (paths.isEmpty()) return;
    }
    const quint64 terminal = m_terminals->typable(agent);
    m_problems.remove(agent);
    ++m_busy[agent];
    bump();
    m_rpc(QStringLiteral("sessions.attach"), {{"id", agent}, {"paths", QJsonArray::fromStringList(paths)}}, [this, agent, terminal, copy](const RpcResult &r) {
        if (!copy.isEmpty()) QFile::remove(copy);
        --m_busy[agent];
        if (!r.ok) {
            const QString path = r.errorData.toObject().value("path").toString();
            m_problems.insert(agent, path.isEmpty() ? r.errorMessage : QFileInfo(path).fileName() + ": " + r.errorMessage);
        } else if (m_terminals->typable(agent) != terminal) {
            m_problems.insert(agent, QStringLiteral("The terminal changed while the file was copied: nothing was pasted."));
        } else if (m_asking(agent)) {
            m_problems.insert(agent, QStringLiteral("Answer that first")); // a key of the path would answer the dialog
        } else {
            // Only pastes: nothing here presses a key.
            for (const auto &step : r.result.toObject().value("type").toArray()) {
                const QString text = step.toObject().value("paste").toString();
                if (!text.isEmpty()) m_terminals->type(agent, pasteInput(text));
            }
        }
        bump();
    });
}

} // namespace sy
