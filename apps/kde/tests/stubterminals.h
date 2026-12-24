// The terminals of this app, as the models see them.
#pragma once

#include "models/questionscontroller.h"

struct StubTerminals : sy::AnswerTerminals {
    quint64 serial = 1;
    QList<QPair<QString, QString>> typed;
    quint64 typable(const QString &) const override { return serial; }
    void type(const QString &agent, const QString &bytes) override { typed << qMakePair(agent, bytes); }
    QStringList screen(const QString &) const override { return {}; }
    void showAsked(const QString &, const QString &) override {}
    QString all() const
    {
        QString out;
        for (const auto &t : typed) out += t.second;
        return out;
    }
};
