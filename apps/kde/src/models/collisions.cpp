#include "models/collisions.h"

namespace sy {

CollisionsController::CollisionsController(RpcFunction rpc, SessionLookup session, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)) {}
void CollisionsController::setSupported(bool on)
{
    m_supported = on;
    if (on) {
        refresh();
    } else {
        m_taken = ++m_asked;
        apply({});
        setPanelOpen(false);
    }
    ++m_revision;
    emit changed();
}

void CollisionsController::refresh()
{
    if (!m_supported) return;
    const int asked = ++m_asked;
    m_rpc(QString::fromLatin1(method::CollisionsList), {}, [this, asked](const RpcResult &r) {
        if (asked <= m_taken || !r.ok) return;
        m_taken = asked;
        apply(r.result.toArray());
        m_rpc(QString::fromLatin1(method::CollisionsNotes), {}, [this, asked](const RpcResult &notes) {
            if (asked != m_taken || !notes.ok) return;
            QStringList read;
            for (const auto &note : notes.result.toArray()) read << note.toString();
            if (read == m_notes) return;
            m_notes = read;
            ++m_revision;
            emit changed();
        });
    });
}

void CollisionsController::apply(const QJsonArray &cards)
{
    if (cards == m_cards) return;
    QStringList left;
    for (const auto &old : std::as_const(m_cards)) left << old.toObject().value("id").toString();
    m_cards = cards;
    m_states.clear();
    for (const auto &value : std::as_const(m_cards)) {
        left.removeAll(value.toObject().value("id").toString());
        for (const auto &side : value.toObject().value("sides").toArray()) {
            const QString id = side.toObject().value("session_id").toString();
            const auto s = m_session(id);
            m_states.insert(id, s ? s->toJson().value("state").toString() + s->toJson().value("reason").toString() : QString());
        }
    }
    ++m_revision;
    emit changed();
    for (const QString &id : std::as_const(left)) {
        if (id == m_diffId) closeDiff();
        emit gone(id);
    }
}

namespace {
QString lineWords(const QJsonObject &side)
{
    const QJsonArray ranges = side.value("ranges").toArray();
    if (side.value("whole").toBool() || ranges.isEmpty()) return QStringLiteral("The whole file");
    QStringList parts;
    bool several = ranges.size() > 1;
    for (const auto &value : ranges) {
        const int from = value.toArray().at(0).toInt(), to = value.toArray().at(1).toInt();
        if (from != to) several = true;
        parts << (from == to ? QString::number(from) : QStringLiteral("%1 to %2").arg(from).arg(to));
    }
    return (several ? QStringLiteral("Lines ") : QStringLiteral("Line ")) + parts.join(QStringLiteral(", "));
}

QString stateWords(const QJsonObject &side)
{
    if (!side.value("pull_url").toString().isEmpty()) return QStringLiteral("Pull request open");
    static const QHash<QString, QString> words{{"running", "Running"}, {"waiting_on_me", "Waiting for you"}, {"review", "In review"},
                                               {"preparing", "Preparing"}, {"done", "Done"}, {"failed", "Failed"}};
    return words.value(side.value("state").toString(), side.value("state").toString());
}
}

QVariantMap CollisionsController::view(const QJsonObject &card) const
{
    const QString id = card.value("id").toString(), path = card.value("path").toString(), second = card.value("second").toString();
    const bool quiet = card.value("quiet").toBool(), generated = card.value("generated").toBool();
    const QString lines = card.value("lines").toString();
    const QJsonArray sides = card.value("sides").toArray();
    const QString count = sides.size() == 2 ? QStringLiteral("two") : sides.size() == 3 ? QStringLiteral("three") : QString::number(sides.size());

    QVariantList rows;
    QStringList others;
    QString secondName;
    for (const auto &value : sides) {
        const QJsonObject side = value.toObject();
        const QString session = side.value("session_id").toString(), name = side.value("name").toString();
        rows << QVariantMap{{"id", session}, {"name", name}, {"line", lineWords(side)}, {"state", stateWords(side)}};
        if (session == second) {
            secondName = name;
            continue;
        }
        QString where = "branch " + side.value("branch").toString();
        const QString pull = side.value("pull_url").toString();
        if (!pull.isEmpty()) where += ", pull request " + pull;
        QString changed = lineWords(side);
        changed[0] = changed[0].toLower();
        others << QStringLiteral("Another agent, \"%1\" (%2), also changes %3, %4.").arg(name, where, path, changed);
    }
    others << QStringLiteral("Keep your change of this file clear of those lines, or tell me how the two fit together.");

    QString action;
    if (const auto s = m_session(second)) {
        if (s->state == SessionState::Done || s->state == SessionState::Failed) action = QStringLiteral("ended");
        else if (s->state == SessionState::WaitingOnMe && s->toJson().value("reason").toString() == QLatin1String("interrupted")) action = QStringLiteral("continue");
        else action = QStringLiteral("tell");
    }
    return {{"id", id},
            {"path", path},
            {"headline", QStringLiteral("%1 is changed by %2 agents").arg(path, count)},
            {"verdict", quiet ? QStringLiteral("You said this is fine.")
                        : generated ? QStringLiteral("A generated file: no notice is made of it.")
                        : lines == "collide" ? QStringLiteral("They will collide when the second one is merged.")
                        : lines == "apart" ? QStringLiteral("Different places of the file: git can merge them.")
                                           : QStringLiteral("The lines could not be compared.")},
            {"muted", quiet || generated},
            {"quiet", quiet},
            {"generated", generated},
            {"sides", rows},
            {"second", second},
            {"secondName", secondName},
            {"action", action},
            {"words", others.join(' ')},
            // Words are typed for one agent: should Core name another second one, they do not move to it.
            {"key", "collision:" + id + ':' + second}};
}

QVariantList CollisionsController::cards() const
{
    QVariantList out;
    for (const auto &card : m_cards) out << view(card.toObject());
    return out;
}

QVariantList CollisionsController::cardsFor(const QString &session) const
{
    QVariantList out;
    for (const auto &value : m_cards) {
        const QJsonObject card = value.toObject();
        if (card.value("quiet").toBool() || card.value("generated").toBool()) continue;
        for (const auto &side : card.value("sides").toArray()) {
            if (side.toObject().value("session_id").toString() != session) continue;
            out << view(card);
            break;
        }
    }
    return out;
}

void CollisionsController::quiet(const QString &id, const QString &scope)
{
    if (!m_supported) return;
    const int asked = ++m_asked;
    m_rpc(QString::fromLatin1(method::CollisionsQuiet), {{"id", id}, {"scope", scope}}, [this, asked](const RpcResult &r) {
        if (!r.ok) {
            emit failed(r.errorMessage);
            refresh();
            return;
        }
        if (asked <= m_taken) return;
        m_taken = asked;
        apply(r.result.toArray());
    });
}

void CollisionsController::took(const Session &session)
{
    const auto known = m_states.find(session.id);
    if (known == m_states.end()) return; // agents report often; only those on a card matter
    const QString now = session.toJson().value("state").toString() + session.toJson().value("reason").toString();
    if (now == *known) return;
    *known = now;
    ++m_revision;
    emit changed();
}

void CollisionsController::sessionsRead()
{
    if (m_cards.isEmpty()) return;
    ++m_revision;
    emit changed();
}

void CollisionsController::setPanelOpen(bool open)
{
    if (m_panel == open) return;
    m_panel = open;
    emit panelChanged();
}

void CollisionsController::openDiff(const QString &id)
{
    m_diffId = id;
    m_diff = {{"path", QString()}, {"sides", QVariantList()}, {"problem", QString()}, {"loading", true}};
    emit diffChanged();
    QHash<QString, QString> names;
    for (const auto &value : std::as_const(m_cards))
        for (const auto &side : value.toObject().value("sides").toArray())
            names.insert(side.toObject().value("session_id").toString(), side.toObject().value("name").toString());
    m_rpc(QString::fromLatin1(method::CollisionsDiff), {{"id", id}}, [this, id, names](const RpcResult &r) {
        if (id != m_diffId) return;
        QVariantList sides;
        const QJsonObject o = r.result.toObject();
        for (const auto &value : o.value("sides").toArray()) {
            const QJsonObject side = value.toObject();
            sides << QVariantMap{{"name", names.value(side.value("session_id").toString())}, {"patch", side.value("patch").toString()},
                                 {"cut", side.value("cut").toBool()}};
        }
        m_diff = {{"path", o.value("path").toString()}, {"sides", sides}, {"problem", r.ok ? QString() : r.errorMessage}, {"loading", false}};
        emit diffChanged();
    });
}

void CollisionsController::closeDiff()
{
    if (m_diffId.isEmpty()) return;
    m_diffId.clear();
    m_diff.clear();
    emit diffChanged();
}

} // namespace sy
