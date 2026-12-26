#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QTest>

#include "app/place.h"

/// The places the desktop's search opens: the table every reader is tested with (crates/proto launcher.json).
class TstPlace : public QObject {
    Q_OBJECT
    static QJsonObject places()
    {
        QFile f(QStringLiteral(SY_LAUNCHER_FIXTURE));
        if (!f.open(QIODevice::ReadOnly)) return {};
        return QJsonDocument::fromJson(f.readAll()).object().value("places").toObject();
    }
    static QString word(Place::Kind kind)
    {
        switch (kind) {
        case Place::Agent: return "agent";
        case Place::Ask: return "ask";
        case Place::Item: return "item";
        case Place::New: return "new";
        case Place::Questions: return "questions";
        case Place::Show: return "show";
        }
        return {};
    }

private Q_SLOTS:
    void every_place_of_the_fixture_is_read()
    {
        const auto good = places().value("good").toArray();
        QVERIFY(good.size() > 5);
        for (const auto &v : good) {
            const auto o = v.toObject();
            const QString text = o.value("text").toString();
            const Place place = parsePlace(text);
            QVERIFY2(word(place.kind) == o.value("kind").toString(), qPrintable(text));
            QCOMPARE(place.id, o.value("id").toString());
        }
    }

    void a_bad_place_only_shows_the_window()
    {
        const auto bad = places().value("bad").toArray();
        QVERIFY(bad.size() > 5);
        for (const auto &v : bad) {
            const Place place = parsePlace(v.toString());
            QVERIFY2(place.kind == Place::Show && place.id.isEmpty(), qPrintable(v.toString()));
        }
        QCOMPARE(parsePlace(QString("item:a") + QChar(0x85)).kind, Place::Show); // a control beyond ASCII
        // 512 characters of an id, not 512 UTF-16 units.
        const QString rail = QString::fromUtf8("\xF0\x9F\x9A\x82");
        QCOMPARE(parsePlace("item:" + rail.repeated(512)).kind, Place::Item);
        QCOMPARE(parsePlace("item:" + rail.repeated(513)).kind, Place::Show);
    }

    void a_text_is_cut_and_cleaned()
    {
        QCOMPARE(cleanText(QString("  fix\nthe\r\tlogin\x1b[31m ") + QChar(0) + QChar(0x2028) + "now" + QChar(0x2029) + QChar(0x9B) + " "),
                 QString("fix the  login[31m  now"));
        QCOMPARE(cleanText(QString(5000, 'a')), QString(2000, 'a'));
        QCOMPARE(cleanText(QString(1999, 'a') + " b"), QString(1999, 'a'));
        const QString rail = QString::fromUtf8("\xF0\x9F\x9A\x82");
        QCOMPARE(cleanText(rail.repeated(2001)), rail.repeated(2000));
    }

    void the_environment_is_emptied_after_reading()
    {
        qputenv("SWITCHYARD_OPEN", "agent:s1");
        qputenv("SWITCHYARD_OPEN_TEXT", "fix it");
        const PlaceAsked asked = takePlaceFromEnvironment();
        QCOMPARE(asked.place, QString("agent:s1"));
        QCOMPARE(asked.text, QString("fix it"));
        QVERIFY(!qEnvironmentVariableIsSet("SWITCHYARD_OPEN"));
        QVERIFY(!qEnvironmentVariableIsSet("SWITCHYARD_OPEN_TEXT"));
        QVERIFY(takePlaceFromEnvironment().place.isEmpty());
    }
};

QTEST_GUILESS_MAIN(TstPlace)
#include "tst_place.moc"
