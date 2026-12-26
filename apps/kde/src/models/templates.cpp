#include "models/templates.h"

#include "models/agentkinds.h"

#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QRegularExpression>
#include <QSaveFile>

namespace sy {

namespace {
const QStringList kOptional{"agent", "host", "repo_path", "base_branch", "branch_pattern", "remote_control"};
constexpr qint64 kImportLimit = 8 * 1024 * 1024;

QString safe(const QString &text, const QString &keep)
{
    QString out;
    for (const QChar c : text) out += c.isLetterOrNumber() || c.isMark() || keep.contains(c) ? c : QLatin1Char('-');
    return out;
}
QString trimmed(QString text, const QString &of)
{
    while (!text.isEmpty() && of.contains(text.front())) text.removeFirst();
    while (!text.isEmpty() && of.contains(text.back())) text.chop(1);
    return text;
}
/// "Claude Code · infra · worktree".
QString lineOf(const QJsonObject &t)
{
    const QString agent = t.value("agent").toString();
    const QString workspace = t.value("workspace").toString();
    const QString folder = t.value("repo_path").toString().section(QLatin1Char('/'), -1);
    QStringList parts{agent.isEmpty() ? QStringLiteral("Default agent") : agent_kinds::name(AgentKind(agent))};
    if (!folder.isEmpty()) parts << folder;
    if (workspace == "scratch") parts << "scratch folder";
    else if (workspace == "worktree") parts << "worktree";
    else if (folder.isEmpty()) parts << "folder";
    return parts.join(QStringLiteral(" \u00b7 "));
}
QJsonObject withoutId(QJsonObject t)
{
    t.remove("id");
    return t;
}
QVariantMap shownMap(const QJsonObject &t, const QString &key)
{
    QVariantMap out = t.toVariantMap();
    out.insert("key", key);
    out.insert("line", lineOf(t));
    return out;
}
QString htmlOf(const QVariantList &parts)
{
    // Line breaks are <br>: a "\n" after a marked word would carry its background over the whole next line.
    QString out = QStringLiteral("<div style=\"white-space: pre-wrap\">");
    for (const auto &value : parts) {
        const QString kind = value.toMap().value("kind").toString();
        const QString text = value.toMap().value("text").toString().toHtmlEscaped().replace(QLatin1Char('\n'), QStringLiteral("<br>"));
        if (kind == "text") out += text;
        else if (kind == "filled") out += QStringLiteral("<span style=\"background-color: #40f57400\">%1</span>").arg(text);
        else out += QStringLiteral("<span style=\"background-color: #70f57400\"><b>%1</b></span>").arg(text);
    }
    return out + QStringLiteral("</div>");
}
} // namespace

QVariantList blankParts(const QString &text, const QVariantMap &values)
{
    // A word of letters, digits, spaces, "-" and "_" between braces (docs/api.md). Marks belong to letters.
    static const QRegularExpression blank(QStringLiteral("\\{([\\p{L}\\p{M}\\p{N} _\\-]+)\\}"), QRegularExpression::UseUnicodePropertiesOption);
    // Only spaces and marks make no name. Checked apart: two repeats around it would be quadratic.
    static const QRegularExpression word(QStringLiteral("[\\p{L}\\p{N}_\\-]"), QRegularExpression::UseUnicodePropertiesOption);
    QVariantList out;
    auto add = [&out](const QString &kind, const QString &part, const QString &name = {}) {
        out << QVariantMap{{"kind", kind}, {"text", part}, {"name", name}};
    };
    qsizetype from = 0;
    // Only the text given here is looked through, once.
    for (auto found = blank.globalMatch(text); found.hasNext();) {
        const auto match = found.next();
        if (!word.match(match.captured(1)).hasMatch()) continue;
        if (match.capturedStart() > from) add("text", text.mid(from, match.capturedStart() - from));
        const QString name = match.captured(1);
        if (values.contains(name)) add("filled", values.value(name).toString(), name);
        else add("blank", match.captured(), name);
        from = match.capturedEnd();
    }
    if (from < text.size()) add("text", text.mid(from));
    return out;
}

QStringList blanksIn(const QString &text)
{
    QStringList out;
    for (const auto &part : blankParts(text, {})) {
        const QString name = part.toMap().value("name").toString();
        if (!name.isEmpty() && !out.contains(name)) out << name;
    }
    return out;
}

QString fillBlanks(const QString &text, const QVariantMap &values)
{
    QString out;
    for (const auto &part : blankParts(text, values)) out += part.toMap().value("text").toString();
    return out;
}

QVariantMap itemValues(const QVariantMap &item)
{
    if (item.isEmpty()) return {};
    const QString source = item.value("source").toString(), url = item.value("url").toString();
    // AWS's text is not ours: in a first prompt it would stand without a fence, so its blank stays empty.
    QVariantMap out{{"title", item.value("title").toString()}, {"description", source == "aws" ? QString() : item.value("body").toString()}};
    // A Slack message's number is an internal id; an AWS item's holds the account, so its title stands for it.
    const QString id = item.value("externalId").toString();
    if (source == "aws") out.insert("ticket", out.value("title"));
    else if (source != "slack") out.insert("ticket", source == "yumdrake" ? shortId(SourceKind::Yumdrake, id) : id);
    if (!url.isEmpty()) {
        out.insert("link", url);
        if (source == "github" && url.contains("/pull/")) out.insert("pull request", url);
    }
    return out;
}

QString branchFrom(const QString &pattern, const QVariantMap &values)
{
    QString name;
    for (const auto &value : blankParts(pattern, values)) {
        const QString kind = value.toMap().value("kind").toString(), text = value.toMap().value("text").toString();
        if (kind == "text") name += safe(text, "/._-");
        else if (kind == "filled") name += safe(value.toMap().value("name") == "ticket" ? text : text.toLower(), "._").left(50);
    }
    // What git refuses in a name: "..", a part that begins with "." or ends with ".lock", an end of "." or "/".
    static const QRegularExpression dots(QStringLiteral("\\.{2,}"));
    auto part = [](QString one) {
        one = trimmed(one.split('-', Qt::SkipEmptyParts).join('-').replace(dots, QStringLiteral(".")), "-.");
        while (one.endsWith(".lock")) one = trimmed(one.chopped(5), "-.");
        return one;
    };
    QStringList parts;
    for (const QString &piece : name.split('/', Qt::SkipEmptyParts))
        if (const QString one = part(piece); !one.isEmpty()) parts << one;
    parts = parts.join('/').left(100).split('/', Qt::SkipEmptyParts);
    if (!parts.isEmpty()) parts.last() = part(parts.last()); // the cut may have left a new end
    parts.removeAll(QString());
    return parts.join('/');
}

TemplatesController::TemplatesController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)) {}

QVariantList TemplatesController::list() const
{
    QVariantList out;
    for (const auto &t : m_list) out << shownMap(t, t.value("id").toString());
    return out;
}

QVariantList TemplatesController::rows() const
{
    QVariantList out;
    auto row = [&](const QString &key, const QJsonObject &saved) {
        QVariantMap one = shownMap(m_drafts.value(key, saved), key);
        one.insert("unsaved", m_drafts.contains(key));
        out << one;
    };
    for (const auto &t : m_list) row(t.value("id").toString(), t);
    for (const QString &key : m_new) row(key, {});
    return out;
}

int TemplatesController::indexOf(const QString &id) const
{
    for (int i = 0; i < m_list.size(); ++i)
        if (m_list[i].value("id").toString() == id) return i;
    return -1;
}

void TemplatesController::select(const QString &key)
{
    if (m_selection == key) return;
    m_selection = key;
    m_problem.clear();
    bump();
}

void TemplatesController::take(const QList<QJsonObject> &list)
{
    const QList<QJsonObject> before = std::exchange(m_list, list);
    for (const QString &key : m_drafts.keys()) {
        if (m_new.contains(key)) continue;
        const auto was = std::find_if(before.begin(), before.end(), [&](const QJsonObject &t) { return t.value("id").toString() == key; });
        const int at = indexOf(key);
        if (was == before.end()) continue;
        const QJsonObject draft = m_drafts.value(key);
        if (at < 0) {
            // Kept under its id: saving it puts it back.
            m_new << key;
            m_report = QStringLiteral("\u201c%1\u201d was deleted elsewhere. Your edits are still here; Save puts it back.")
                           .arg(draft.value("name").toString());
            continue;
        }
        QJsonObject merged = m_list[at];
        QStringList fields = was->keys() + draft.keys();
        fields.removeDuplicates();
        for (const QString &field : std::as_const(fields)) {
            if (draft.value(field) == was->value(field)) continue;
            if (draft.contains(field)) merged.insert(field, draft.value(field));
            else merged.remove(field);
        }
        if (merged == m_list[at]) m_drafts.remove(key);
        else m_drafts.insert(key, merged);
    }
}

void TemplatesController::reload()
{
    const int asked = ++m_asked, before = m_changes;
    m_rpc(QStringLiteral("templates.list"), {}, [this, asked, before](const RpcResult &r) {
        if (asked != m_asked) return;
        if (r.ok && before != m_changes) return reload(); // it may be the list from before that change
        if (!r.ok) {
            if (r.errorCode != error_code::MethodNotFound) return;
            m_supported = false;
            m_list.clear();
        } else {
            m_supported = true;
            QList<QJsonObject> list;
            for (const auto &value : r.result.toArray()) list << value.toObject();
            take(list);
            if (m_selection.isEmpty() && !m_list.isEmpty()) m_selection = m_list.first().value("id").toString();
        }
        bump();
    });
}

QVariantMap TemplatesController::get(const QString &key) const
{
    if (m_drafts.contains(key)) return m_drafts.value(key).toVariantMap();
    const int at = indexOf(key);
    return at < 0 ? QVariantMap() : m_list[at].toVariantMap();
}

QVariantMap TemplatesController::stored(const QString &key) const
{
    const int at = indexOf(key);
    return at < 0 ? QVariantMap() : m_list[at].toVariantMap();
}

void TemplatesController::edit(const QString &key, const QString &field, const QVariant &value)
{
    const int at = indexOf(key);
    if (at < 0 && !m_drafts.contains(key)) return;
    QJsonObject draft = m_drafts.value(key, at < 0 ? QJsonObject() : m_list[at]);
    const QJsonValue set = QJsonValue::fromVariant(value);
    if (kOptional.contains(field) && (!value.isValid() || set.isNull() || set.toString("-").isEmpty())) draft.remove(field);
    else draft.insert(field, set);
    if (at >= 0 && draft == m_list[at]) m_drafts.remove(key);
    else m_drafts.insert(key, draft);
    bump();
}

QString TemplatesController::add(const QVariantMap &values)
{
    const QString key = QStringLiteral("new-%1").arg(++m_made);
    QJsonObject draft{{"name", ""}, {"color", "grey"}, {"workspace", "worktree"}, {"first_prompt", ""}};
    const QJsonObject given = QJsonObject::fromVariantMap(values);
    for (auto it = given.begin(); it != given.end(); ++it)
        if (it.key() != "id" && it.key() != "key" && it.key() != "line" && it.key() != "unsaved") draft.insert(it.key(), it.value());
    m_drafts.insert(key, draft);
    m_new << key;
    m_selection = key;
    m_problem.clear();
    bump();
    return key;
}

void TemplatesController::revert(const QString &key)
{
    m_drafts.remove(key);
    m_problem.clear();
    if (m_new.removeAll(key) > 0 && m_selection == key) m_selection = m_list.isEmpty() ? QString() : m_list.first().value("id").toString();
    bump();
}

void TemplatesController::put(const QJsonObject &saved)
{
    const int at = indexOf(saved.value("id").toString());
    if (at < 0) m_list << saved;
    else m_list[at] = saved;
}

void TemplatesController::write(const QJsonObject &values, std::function<void(const QJsonObject &)> done)
{
    m_problem.clear();
    m_rpc(QStringLiteral("templates.save"), {{"template", values}}, [this, done](const RpcResult &r) {
        if (!r.ok) m_problem = r.errorMessage;
        else {
            ++m_changes;
            put(r.result.toObject());
        }
        if (done) done(r.ok ? r.result.toObject() : QJsonObject());
        bump();
    });
}

void TemplatesController::save(const QString &key)
{
    if (!m_drafts.contains(key) || m_saving.contains(key)) return; // a double click saves once
    const QJsonObject sent = m_drafts.value(key);
    m_saving.insert(key);
    write(sent, [this, key, sent](const QJsonObject &result) {
        m_saving.remove(key);
        const QString id = result.value("id").toString();
        if (id.isEmpty()) return; // what was typed stays
        // What was typed while it was on its way is still to be saved.
        const QJsonObject now = m_drafts.take(key);
        if (!now.isEmpty() && now != sent) {
            QJsonObject later = now;
            later.insert("id", id);
            m_drafts.insert(id, later);
        }
        m_new.removeAll(key);
        if (m_selection == key) m_selection = id;
        emit saved(key);
    });
}

void TemplatesController::duplicate(const QString &key)
{
    QJsonObject copy = QJsonObject::fromVariantMap(get(key));
    if (copy.isEmpty()) return;
    copy.insert("id", "");
    copy.insert("name", (copy.value("name").toString() + " copy").left(100));
    write(copy, [this](const QJsonObject &result) {
        if (!result.isEmpty()) m_selection = result.value("id").toString();
    });
}

void TemplatesController::remove(const QString &key)
{
    if (m_new.contains(key)) return revert(key);
    const int at = indexOf(key);
    if (at < 0) return;
    const QJsonObject gone = m_list[at];
    QStringList order;
    for (const auto &t : std::as_const(m_list)) order << t.value("id").toString();
    m_problem.clear();
    m_rpc(QStringLiteral("templates.delete"), {{"id", key}}, [this, key, gone, order](const RpcResult &r) {
        if (!r.ok) {
            m_problem = r.errorMessage;
            bump();
            return;
        }
        ++m_changes;
        m_gone.append({gone, order});
        m_drafts.remove(key);
        const int at = indexOf(key);
        if (at >= 0) m_list.removeAt(at);
        if (m_selection == key)
            m_selection = m_list.isEmpty() ? QString() : m_list[std::min<qsizetype>(std::max(at, 0), m_list.size() - 1)].value("id").toString();
        bump();
    });
}

void TemplatesController::undoDelete()
{
    if (m_gone.isEmpty()) return;
    const auto [back, order] = m_gone.takeLast();
    write(back, [this, back, order](const QJsonObject &result) {
        if (result.isEmpty()) {
            m_gone.append({back, order}); // still to be put back
            return;
        }
        m_selection = back.value("id").toString();
        sort(order);
    });
    bump();
}

void TemplatesController::sort(const QStringList &ids)
{
    m_rpc(QStringLiteral("templates.sort"), {{"ids", QJsonArray::fromStringList(ids)}}, [this](const RpcResult &r) {
        if (!r.ok) {
            m_problem = r.errorMessage;
            bump();
            return reload();
        }
        ++m_changes;
        QList<QJsonObject> list;
        for (const auto &value : r.result.toArray()) list << value.toObject();
        take(list);
        bump();
    });
}

void TemplatesController::move(int from, int to)
{
    if (from < 0 || from >= m_list.size()) return; // a new one has no place yet
    to = std::clamp<int>(to, 0, int(m_list.size()) - 1);
    if (from == to) return;
    m_list.move(from, to);
    QStringList ids;
    for (const auto &t : std::as_const(m_list)) ids << t.value("id").toString();
    bump();
    sort(ids);
}

void TemplatesController::exportFile(const QUrl &file)
{
    QJsonArray out;
    for (const auto &t : std::as_const(m_list)) out << t;
    QSaveFile to(file.toLocalFile());
    const bool written = to.open(QIODevice::WriteOnly) && to.write(QJsonDocument(out).toJson()) >= 0 && to.commit();
    m_report = written ? QStringLiteral("%1 %2 written.").arg(out.size()).arg(out.size() == 1 ? "template" : "templates")
                       : "The file was not written: " + to.errorString();
    bump();
}

/// Adds what is not there yet and never changes a template that is.
void TemplatesController::importFile(const QUrl &file)
{
    QFile from(file.toLocalFile());
    QString why;
    QJsonDocument document;
    if (!from.open(QIODevice::ReadOnly)) why = from.errorString();
    else if (from.size() > kImportLimit) why = QStringLiteral("it is larger than 8 MB.");
    else if (document = QJsonDocument::fromJson(from.readAll()); !document.isArray()) why = QStringLiteral("it is not a list of templates.");
    if (!why.isEmpty()) {
        m_report = "The file was not read: " + why;
        bump();
        return;
    }
    const QJsonArray found = document.array();
    QList<QJsonObject> add;
    int there = 0, nameless = 0;
    for (const auto &value : std::as_const(found)) {
        QJsonObject one = value.toObject();
        if (one.value("name").toString().isEmpty()) {
            ++nameless;
            continue;
        }
        if (std::any_of(m_list.cbegin(), m_list.cend(), [&](const QJsonObject &t) { return withoutId(t) == withoutId(one); })) {
            ++there;
            continue;
        }
        if (indexOf(one.value("id").toString()) >= 0) one.insert("id", "");
        add << one;
    }
    const QString left = nameless == 0 ? QString()
        : nameless == 1 ? QStringLiteral(" 1 entry has no name and was left out.")
        : QStringLiteral(" %1 entries have no name and were left out.").arg(nameless);
    if (add.isEmpty()) {
        m_report = (there > 0 ? QStringLiteral("All of them are already there.") : nameless > 0 ? QString() : QStringLiteral("This file has no templates."))
            + (there > 0 || nameless == 0 ? left : left.mid(1));
        bump();
        return;
    }
    struct Count { int left, added = 0, failed = 0; QString why; };
    auto count = std::make_shared<Count>(Count{int(add.size())});
    for (const auto &one : std::as_const(add)) {
        write(one, [this, count, there, left](const QJsonObject &result) {
            if (result.isEmpty()) { ++count->failed; count->why = m_problem; }
            else ++count->added;
            if (--count->left > 0) return;
            m_report = QStringLiteral("%1 %2 added").arg(count->added).arg(count->added == 1 ? "template" : "templates");
            if (there > 0) m_report += QStringLiteral(", %1 already there").arg(there);
            m_report += count->failed > 0 ? QStringLiteral(", %1 could not be added: %2").arg(count->failed).arg(count->why) : QStringLiteral(".");
            m_report += left;
        });
    }
}

void TemplatesController::fromSession(const QString &sessionId)
{
    m_rpc(QStringLiteral("templates.from_session"), {{"id", sessionId}}, [this](const RpcResult &r) {
        if (r.ok) emit proposed(r.result.toObject().toVariantMap());
        else {
            m_problem = r.errorMessage;
            bump();
        }
    });
}

QVariantMap TemplatesController::use(const QVariantMap &values, const QVariantMap &item, const QVariantMap &typed, bool html) const
{
    const QString prompt = values.value("first_prompt").toString(), pattern = values.value("branch_pattern").toString();
    QVariantMap filled = itemValues(item);
    QStringList blanks;
    for (const QString &name : blanksIn(prompt + '\n' + pattern))
        if (!filled.contains(name)) blanks << name;
    bool complete = true;
    for (const QString &name : std::as_const(blanks)) {
        const QString text = typed.value(name).toString();
        if (text.trimmed().isEmpty()) complete = false;
        else filled.insert(name, text);
    }
    return {{"blanks", blanks},
            {"message", fillBlanks(prompt, filled)},
            {"branch", pattern.isEmpty() ? QString() : branchFrom(pattern, filled)},
            {"complete", complete},
            {"html", html ? htmlOf(blankParts(prompt, filled)) : QString()}};
}

QVariantMap TemplatesController::preview(const QString &text) const
{
    static const QVariantMap sample{{"ticket", "DO-4755"}, {"title", "Add alarm for NAT gateway port exhaustion"},
                                    {"link", "https://example.atlassian.net/browse/DO-4755"}, {"description", "Builds failed for 40 minutes before anybody noticed."},
                                    {"pull request", "https://github.com/example/infra/pull/231"}};
    return {{"blanks", blanksIn(text)}, {"html", htmlOf(blankParts(text, sample))}};
}

} // namespace sy
