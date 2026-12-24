// The terminals of this app, as the models see them.
#pragma once

#include "models/questionscontroller.h"

struct StubTerminals : sy::AnswerTerminals {
    quint64 serial = 1;
    QList<QPair<QString, QString>> typed;
    sy::TerminalUse used;
    std::function<void(const QString &)> onType; // what happens while something is typed
    sy::TerminalUse use(const QString &) const override { return used; }
    quint64 typable(const QString &) const override { return serial; }
    void type(const QString &agent, const QString &bytes) override {
        typed << qMakePair(agent, bytes);
        if (bytes.startsWith("\x1b[200~")) ++used.inputs; // as TerminalHost counts the app's own pastes
        if (onType) onType(bytes);
    }
    QStringList screen(const QString &) const override { return {}; }
    void showAsked(const QString &, const QString &) override {}
    QString all() const
    {
        QString out;
        for (const auto &t : typed) out += t.second;
        return out;
    }
};
