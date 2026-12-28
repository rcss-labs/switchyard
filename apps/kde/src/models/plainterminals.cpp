#include "models/plainterminals.h"

#include <QDir>
#include <QFileInfo>
#include <QUuid>

namespace sy {

PlainTerminals::PlainTerminals(QString home, QObject *parent) : QObject(parent), m_home(QDir::cleanPath(std::move(home))) {}

int PlainTerminals::find(const QString &id) const
{
    for (int i = 0; i < m_rows.size(); ++i)
        if (m_rows[i].id == id) return i;
    return -1;
}

QVariantList PlainTerminals::rows() const
{
    QVariantList out;
    for (const Row &r : m_rows)
        out << QVariantMap{{"id", r.id}, {"name", r.name}, {"folder", r.folder}, {"missing", !QDir(r.folder).exists()}, {"open", r.open}};
    return out;
}

QStringList PlainTerminals::openNames() const
{
    QStringList out;
    for (const Row &r : m_rows)
        if (r.open) out << r.name;
    return out;
}

QString PlainTerminals::folderOf(const QString &id) const { const int i = find(id); return i < 0 ? QString() : m_rows[i].folder; }
QString PlainTerminals::nameOf(const QString &id) const { const int i = find(id); return i < 0 ? QString() : m_rows[i].name; }

QString PlainTerminals::nameFor(const QString &folder) const
{
    QString base = folder == m_home ? QStringLiteral("Home") : QFileInfo(folder).fileName();
    if (base.isEmpty()) base = QStringLiteral("Root");
    QStringList taken;
    for (const Row &r : m_rows) taken << r.name;
    QString name = base;
    for (int n = 2; taken.contains(name); ++n) name = base + QLatin1Char(' ') + QString::number(n);
    return name;
}

void PlainTerminals::touch(bool kept)
{
    emit changed();
    if (kept && keep) keep();
}

QString PlainTerminals::add(const QString &folder)
{
    // As given: a folder's name may begin or end with a space.
    const QString path = folder.trimmed().isEmpty() ? m_home : QDir::cleanPath(folder);
    Row row{QStringLiteral("term-") + QUuid::createUuid().toString(QUuid::WithoutBraces), nameFor(path), path, false};
    m_rows << row;
    touch(true);
    return row.id;
}

void PlainTerminals::rename(const QString &id, const QString &name)
{
    const int i = find(id);
    const QString trimmed = name.simplified();
    if (i < 0 || trimmed.isEmpty() || m_rows[i].name == trimmed) return;
    m_rows[i].name = trimmed;
    touch(true);
}

void PlainTerminals::remove(const QString &id)
{
    const int i = find(id);
    if (i < 0) return;
    m_rows.removeAt(i);
    if (m_selected == id) select({});
    touch(true);
}

void PlainTerminals::select(const QString &id)
{
    const QString now = has(id) ? id : QString();
    if (m_selected == now) return;
    m_selected = now;
    emit selectedChanged();
}

void PlainTerminals::useHome(const QString &id)
{
    const int i = find(id);
    if (i < 0 || m_rows[i].folder == m_home) return;
    m_rows[i].folder = m_home;
    touch(true);
}

bool PlainTerminals::folderMissing(const QString &id) const
{
    const int i = find(id);
    return i >= 0 && !QDir(m_rows[i].folder).exists();
}

void PlainTerminals::recheck() { emit changed(); }

void PlainTerminals::setOpen(const QString &id, bool open)
{
    const int i = find(id);
    if (i < 0 || m_rows[i].open == open) return;
    m_rows[i].open = open;
    touch(false);
}

QVariantList PlainTerminals::saved() const
{
    QVariantList out;
    for (const Row &r : m_rows) out << QVariantMap{{"id", r.id}, {"name", r.name}, {"folder", r.folder}};
    return out;
}

void PlainTerminals::restore(const QVariantList &saved)
{
    m_rows.clear();
    for (const QVariant &v : saved) {
        const QVariantMap m = v.toMap();
        const QString id = m.value("id").toString(), folder = m.value("folder").toString();
        if (id.isEmpty() || folder.isEmpty() || find(id) >= 0) continue;
        const QString name = m.value("name").toString().simplified();
        m_rows << Row{id, name.isEmpty() ? nameFor(folder) : name, folder, false};
    }
    touch(false);
}

} // namespace sy
