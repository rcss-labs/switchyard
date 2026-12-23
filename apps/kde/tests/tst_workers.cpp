// The workers diagram without a window: where the boxes and lines go (the rules of the layout, the same cases as the
// Mac app's WorkersLayoutTests) and when Core is asked.
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QSignalSpy>
#include <QtTest>

#include <atomic>
#include <memory>
#include <thread>

#include "models/workerscontroller.h"
#include "models/workerslayout.h"

using namespace sy;

static Worker mainWorker(WorkerState state = WorkerState::Running)
{
    Worker w;
    w.id = "main"; w.kind = WorkerKind::Main; w.title = "Main agent"; w.state = state;
    return w;
}
static Worker sub(const QString &id, const QString &parent = "main", WorkerState state = WorkerState::Running)
{
    Worker w;
    w.id = id; w.parent = parent; w.title = "Job " + id; w.state = state;
    return w;
}
static Worker done(const QString &id, const QString &parent = "main") { return sub(id, parent, WorkerState::Done); }
static QList<Worker> doneUnderMain(int count)
{
    QList<Worker> out{mainWorker()};
    for (int i = 1; i <= count; ++i) out << done(QString("w%1").arg(i));
    return out;
}

/// Trees of many shapes: every worker hangs under one of those before it.
static QList<Worker> tree(int count, int spread)
{
    quint64 seed = quint64(count * 31 + spread);
    auto random = [&](int n) { seed = seed * 6364136223846793005ULL + 1442695040888963407ULL; return int((seed >> 33) % quint64(n)); };
    QList<Worker> out{mainWorker()};
    for (int i = 1; i < count; ++i) {
        const QString parent = out[qMax(0, out.size() - 1 - random(spread))].id;
        const QString under = random(3) == 0 ? QString("main") : parent;
        out << sub(QString("w%1").arg(i), under, random(2) == 0 ? WorkerState::Running : WorkerState::Done);
    }
    return out;
}

static QHash<QString, QRectF> frames(const WorkersLayout &layout)
{
    QHash<QString, QRectF> out;
    for (const auto &b : layout.boxes) out.insert(b.id, b.frame);
    return out;
}
static QMap<QString, int> folded(const WorkersLayout &layout)
{
    QMap<QString, int> out;
    for (const auto &b : layout.boxes) if (b.fold) out[b.parent] = b.count;
    return out;
}
static QStringList running(const WorkersLayout &layout)
{
    QStringList out;
    for (const auto &l : layout.lines) if (l.running) out << l.to;
    return out;
}
static const WorkersLine *lineTo(const WorkersLayout &layout, const QString &id)
{
    for (const auto &l : layout.lines) if (l.to == id) return &l;
    return nullptr;
}

/// What real sessions hold: a thousand workers, most of them finished commands directly under main.
static QList<Worker> thousand()
{
    QList<Worker> out{mainWorker()};
    for (int i = 1; i <= 999; ++i) {
        const bool busy = i == 200 || i == 600 || i == 990 || i == 995;
        const QString parent = i == 995 ? "w994" : i == 994 ? "w10" : i % 97 == 0 ? QString("w%1").arg(i - 1) : QString("main");
        Worker w = sub(QString("w%1").arg(i), parent, busy ? WorkerState::Running : WorkerState::Done);
        w.kind = WorkerKind::Command;
        out << w;
    }
    return out;
}

static QJsonObject json(const QString &id, const QString &state, const QString &parent = "main")
{
    return {{"id", id}, {"parent", id == "main" ? QJsonValue(QJsonValue::Null) : QJsonValue(parent)}, {"kind", id == "main" ? "main" : "subagent"},
            {"title", "Job " + id}, {"state", state}, {"role", QJsonValue::Null}, {"model", "claude-sonnet-5-6"},
            {"started_at", "2026-12-23T10:00:00.123456789Z"}, {"ended_at", QJsonValue::Null}, {"activity", QJsonValue::Null}};
}

/// A Core that answers what the test says, at once.
struct StubCore {
    QJsonObject answer{{"supported", true}, {"workers", QJsonArray{json("main", "running"), json("a", "done")}}};
    std::optional<int> error;
    QStringList asked;
    RpcFunction rpc()
    {
        return [this](const QString &method, const QJsonObject &params, std::function<void(const RpcResult &)> done) {
            asked << method + " " + params.value("id").toString() + (params.contains("worker") ? " " + params.value("worker").toString() : QString());
            RpcResult r;
            r.ok = !error;
            if (error) { r.errorCode = *error; r.errorMessage = "boom"; }
            else if (method == "sessions.worker") r.result = QJsonObject{{"task", "Do it"}, {"steps", QJsonArray{QJsonObject{{"at", "2026-12-23T10:00:01Z"}, {"text", "Read a file"}}}}};
            else r.result = answer;
            done(r);
        };
    }
    int count(const QString &method) const { int n = 0; for (const auto &a : asked) if (a.startsWith(method + " ")) ++n; return n; }
};

class TstWorkers : public QObject {
    Q_OBJECT
private slots:
    void boxesNeverOverlap()
    {
        for (int count : {1, 2, 4, 5, 6, 13, 41, 60}) {
            for (int spread : {1, 3, 9}) {
                const auto layout = layoutWorkers(tree(count, spread));
                const auto context = qPrintable(QString("%1 workers, spread %2").arg(count).arg(spread));
                int workers = 0, counted = 0;
                for (const auto &b : layout.boxes) if (!b.fold) ++workers;
                for (int n : folded(layout)) counted += n;
                QVERIFY2(workers + counted == count, context);
                QCOMPARE(layout.lines.size(), layout.boxes.size() - 1);
                const QRectF picture(QPointF(0, 0), layout.size);
                for (int i = 0; i < layout.boxes.size(); ++i) {
                    QVERIFY2(picture.contains(layout.boxes[i].frame), context);
                    for (int j = i + 1; j < layout.boxes.size(); ++j) QVERIFY2(!layout.boxes[i].frame.intersects(layout.boxes[j].frame), context);
                }
                // Lines run in right angles from the parent to the child and cross no box.
                const auto at = frames(layout);
                for (const auto &line : layout.lines) {
                    const QRectF from = at.value(line.from), to = at.value(line.to);
                    QCOMPARE(line.points.first(), QPointF(from.center().x(), from.bottom()));
                    QCOMPARE(line.points.last(), QPointF(to.center().x(), to.top()));
                    for (int i = 0; i + 1 < line.points.size(); ++i) {
                        const QPointF p = line.points[i], q = line.points[i + 1];
                        QVERIFY2(p.x() == q.x() || p.y() == q.y(), context);
                        const QRectF segment = QRectF(QPointF(qMin(p.x(), q.x()), qMin(p.y(), q.y())), QPointF(qMax(p.x(), q.x()), qMax(p.y(), q.y())))
                                                   .adjusted(-0.25, -0.25, 0.25, 0.25);
                        for (const auto &box : layout.boxes)
                            if (box.id != line.from && box.id != line.to)
                                QVERIFY2(!box.frame.intersects(segment), qPrintable("the line to " + line.to + " crosses " + box.id));
                    }
                }
            }
        }
    }

    void fiveWorkersFitAPanelOf720Points()
    {
        QList<Worker> five{mainWorker()};
        for (int i = 1; i <= 4; ++i) five << sub(QString("w%1").arg(i));
        const auto layout = layoutWorkers(five);
        QCOMPARE(layout.boxes.size(), 5);
        QCOMPARE(layout.boxes.first().frame.size(), QSizeF(208, 66));
        QVERIFY(layout.size.width() <= 719);
        QCOMPARE(WorkersViewport::fit(layout, {719, 700}).scale, 1.0);
    }

    void aNewSiblingDoesNotReorderTheOthers()
    {
        QList<Worker> workers{mainWorker()};
        QHash<QString, QRectF> before;
        for (int i = 1; i <= 11; ++i) {
            workers << sub(QString("w%1").arg(i));
            if (i == 2) workers << sub("deep", "w1");
            const auto after = frames(layoutWorkers(workers));
            QStringList names;
            for (int n = 1; n <= i; ++n) names << QString("w%1").arg(n);
            QStringList reading = names;
            for (const auto &n : names) QVERIFY(after.contains(n));
            std::sort(reading.begin(), reading.end(), [&](const QString &a, const QString &b) {
                return std::make_pair(after[a].top(), after[a].left()) < std::make_pair(after[b].top(), after[b].left());
            });
            QCOMPARE(reading, names); // read row by row
            // Once the siblings fill a row, nobody who is already there moves: the diagram is held by the main box.
            QHash<QString, QRectF> held;
            for (auto it = after.cbegin(); it != after.cend(); ++it) held.insert(it.key(), it.value().translated(-after["main"].topLeft()));
            if (i > 3) for (auto it = before.cbegin(); it != before.cend(); ++it) QCOMPARE(held.value(it.key()), it.value());
            before = held;
        }
    }

    void finishedOnesFoldAboveEighteenInStepsOfSix()
    {
        QVERIFY(folded(layoutWorkers(doneUnderMain(18))).isEmpty());
        // Six go at once, so the picture moves once for six finished ones and not for each: 13 to 18 stay.
        const QList<QPair<int, int>> cases{{19, 6}, {20, 6}, {24, 6}, {25, 12}, {30, 12}, {31, 18}, {61, 48}};
        for (const auto &[count, hidden] : cases) QCOMPARE(folded(layoutWorkers(doneUnderMain(count))), (QMap<QString, int>{{"main", hidden}}));
        const auto at = frames(layoutWorkers(doneUnderMain(19)));
        for (int i = 1; i <= 6; ++i) QVERIFY(!at.contains(QString("w%1").arg(i))); // the oldest
        for (int i = 7; i <= 19; ++i) QVERIFY(at.contains(QString("w%1").arg(i)));

        QList<Worker> more{mainWorker()};
        for (int i = 1; i <= 3; ++i) more << sub(QString("r%1").arg(i));
        const WorkerState ended[] = {WorkerState::Done, WorkerState::Failed, WorkerState::Stopped};
        for (int i = 1; i <= 10; ++i) more << sub(QString("a%1").arg(i), "main", ended[i % 3]);
        for (int i = 1; i <= 12; ++i) more << done(QString("b%1").arg(i), "r1"); // 25 workers: 12 fold
        QCOMPARE(folded(layoutWorkers(more)), (QMap<QString, int>{{"main", 10}, {"r1", 2}})); // each parent has its own box
    }

    void aRunningDescendantIsNeverFolded()
    {
        QList<Worker> workers{mainWorker(), done("old"), done("middle", "old"), sub("busy", "middle"), done("asking"),
                              sub("waits", "asking", WorkerState::Waiting)};
        for (int i = 1; i <= 80; ++i) workers << done(QString("w%1").arg(i));
        const auto layout = layoutWorkers(workers);
        const auto at = frames(layout);
        for (const char *id : {"old", "middle", "busy", "asking", "waits"}) QVERIFY2(at.contains(id), id);
        QCOMPARE(folded(layout).value("main"), 72);
    }

    /// What Core should not send must not lose a box.
    void anUnknownParentAndALoopHangUnderMain()
    {
        const auto layout = layoutWorkers({mainWorker(), sub("lost", "nobody"), sub("a", "b"), sub("b", "a"), sub("a", "main")});
        QCOMPARE(layout.boxes.size(), 4); // a repeated id counts once
        QCOMPARE(lineTo(layout, "lost")->from, QString("main"));
        int underMain = 0;
        for (const auto &l : layout.lines) if (l.from == "main") ++underMain;
        QVERIFY(underMain >= 2);
    }

    /// Parents come from logs: they may form loops, name themselves or come later in the list.
    void aLoopOfParentsStillShowsEveryBox()
    {
        const QList<Worker> workers{mainWorker(), sub("a", "b"), sub("b", "a"), sub("self", "self"), sub("x", "y"), sub("y", "z"),
                                    sub("z", "x"), sub("early", "late"), sub("late"), sub("tail", "x")};
        const auto layout = layoutWorkers(workers);
        QCOMPARE(layout.boxes.size(), workers.size());
        QCOMPARE(layout.lines.size(), workers.size() - 1);
        QCOMPARE(lineTo(layout, "early")->from, QString("late"));
        // The same among finished ones, where folding walks up and down them.
        QList<Worker> many{mainWorker(), done("p", "q"), done("q", "p"), sub("busy", "q")};
        for (int i = 1; i <= 100; ++i) many << done(QString("w%1").arg(i), QString("w%1").arg(i % 100 + 1));
        const auto after = layoutWorkers(many);
        QVERIFY(frames(after).contains("busy"));
        int count = 0;
        for (const auto &b : after.boxes) count += b.fold ? b.count : 1;
        QCOMPARE(count, many.size()); // every worker is a box or counted in one
    }

    /// A chain that runs into a loop: only the one that was asked about moves to the main agent, so the loop behind it
    /// is still broken in its own turn and nobody is lost.
    void aTailIntoALoopLosesNobody()
    {
        const auto layout = layoutWorkers({mainWorker(), sub("tail", "x"), sub("x", "y"), sub("y", "x")});
        QCOMPARE(layout.boxes.size(), 4);
        QCOMPARE(layout.lines.size(), 3);
    }

    void aTailIntoALoopOfFinishedOnesFoldsAndEnds()
    {
        QList<Worker> many{mainWorker(), done("tail", "x"), done("x", "y"), done("y", "x")};
        for (int i = 1; i <= 30; ++i) many << done(QString("w%1").arg(i));
        // A layout that never ends would hang the window: it is given two seconds, on a thread of its own.
        struct Result { std::atomic<bool> ready{false}; WorkersLayout layout; };
        auto result = std::make_shared<Result>();
        std::thread([result, many] { result->layout = layoutWorkers(many); result->ready = true; }).detach();
        QTRY_VERIFY_WITH_TIMEOUT(result->ready.load(), 2000);
        int count = 0;
        for (const auto &b : result->layout.boxes) count += b.fold ? b.count : 1;
        QCOMPARE(count, many.size());
    }

    void aThousandWorkersLeaveAReadablePicture()
    {
        const auto workers = thousand();
        QElapsedTimer clock;
        clock.start();
        const auto layout = layoutWorkers(workers);
        const qint64 taken = clock.nsecsElapsed() / 1000;
        qInfo() << "layout of" << workers.size() << "workers:" << taken << "us," << layout.boxes.size() << "boxes," << layout.size;
        QVERIFY(taken < 250000);
        QVERIFY(layout.boxes.size() <= 30);
        const auto at = frames(layout);
        for (const char *id : {"w10", "w200", "w600", "w990", "w994", "w995"}) QVERIFY2(at.contains(id), id);
        QVERIFY(WorkersViewport::fit(layout, {719, 690}).scale >= 0.75);
        // And a chain a thousand deep, which real logs should never hold, neither hangs nor crashes.
        QList<Worker> chain{mainWorker()};
        for (int i = 1; i <= 999; ++i) chain << sub(QString("c%1").arg(i), i == 1 ? QString("main") : QString("c%1").arg(i - 1));
        QCOMPARE(layoutWorkers(chain).boxes.size(), 1000);
    }

    void linesToRunningBoxesAreMarked()
    {
        QCOMPARE(running(layoutWorkers({mainWorker(), sub("a"), done("b")})), QStringList{"a"});
    }

    void fitShowsEverythingAndNewWorkDoesNotMoveTheMainBox()
    {
        const auto layout = layoutWorkers(tree(41, 3));
        const QSizeF view(719, 600);
        const auto fit = WorkersViewport::fit(layout, view);
        QVERIFY(fit.scale < 1);
        const QPointF offset = fit.offset(layout);
        QVERIFY(offset.x() >= -0.5 && offset.y() >= -0.5);
        QVERIFY(offset.x() + layout.size.width() * fit.scale <= view.width() + 0.5);
        QVERIFY(offset.y() + layout.size.height() * fit.scale <= view.height() + 0.5);
        // Moved or zoomed by the owner: the main box stays where it is on screen.
        auto mainOnScreen = [](const QList<Worker> &workers, const WorkersViewport &v) {
            const auto l = layoutWorkers(workers);
            return frames(l).value("main").topLeft() * v.scale + v.offset(l);
        };
        const auto kept = fit.zoomed(2, {300, 200}, fit.scale);
        QCOMPARE(kept.scale, fit.scale * 2);
        QCOMPARE(mainOnScreen({mainWorker(), sub("a")}, kept), mainOnScreen({mainWorker(), sub("a"), sub("b")}, kept));
        QCOMPARE(kept.zoomed(100, {0, 0}, fit.scale).scale, 2.0);
        QCOMPARE(kept.zoomed(0.001, {0, 0}, 0.2).scale, 0.2);
    }

    void itOpensNoSmallerThanSevenTenthsAndFitStillShowsEverything()
    {
        const QSizeF view(719, 600);
        const auto small = layoutWorkers({mainWorker(), sub("a"), sub("b")});
        QCOMPARE(WorkersViewport::opening(small, view), WorkersViewport::fit(small, view));
        QList<Worker> many{mainWorker()};
        for (int i = 1; i <= 60; ++i) many << sub(QString("w%1").arg(i));
        const auto large = layoutWorkers(many);
        QVERIFY(WorkersViewport::fit(large, view).scale < 0.7);
        const auto opened = WorkersViewport::opening(large, view);
        QCOMPARE(opened.scale, 0.7);
        const QRectF box = large.boxes.first().frame;
        const QPointF offset = opened.offset(large);
        QVERIFY(qAbs(box.center().x() * 0.7 + offset.x() - view.width() / 2) < 0.5); // the main box is in the middle
        QVERIFY(qAbs(box.top() * 0.7 + offset.y() - 20 * 0.7) < 0.5);              // and at the top
    }

    void aBoxSaysItsJobStateTimeAndParent()
    {
        const QDateTime now = QDateTime::fromSecsSinceEpoch(100000);
        Worker w = sub("a");
        w.title = "Side panel"; w.model = "claude-sonnet-5-6"; w.startedAt = now.addSecs(-40);
        QCOMPARE(workerDuration(w, now), QString("40s"));
        QCOMPARE(workerDuration(w, now.addSecs(1)), QString("41s"));
        QCOMPARE(workerDuration(w, now.addSecs(320)), QString("6m"));
        QCOMPARE(workerDuration(w, now.addSecs(4280)), QString("1h 12m"));
        QCOMPARE(workerSubtitle(w, now), QString("Sonnet 5.6 \u00b7 40s"));
        QCOMPARE(workerStatus(w), QString("Running"));
        w.activity = "Editing a file";
        QCOMPARE(workerStatus(w), QString("Editing a file"));
        QCOMPARE(workerAccessibleName(w, "Main agent"), QString("Side panel, running, started by Main agent"));
        w.state = WorkerState::Failed;
        w.endedAt = now.addSecs(20);
        QCOMPARE(workerDuration(w, now.addSecs(9999)), QString("1m"));
        QCOMPARE(workerStatus(w), QString("Failed")); // how it ended, not what it last did
        // A command has no model; a stopped one without an end has no time.
        Worker c = sub("c", "main", WorkerState::Stopped);
        c.kind = WorkerKind::Command; c.startedAt = now;
        QCOMPARE(workerSubtitle(c, now), QString("Background"));
        QCOMPARE(workerStatus(c), QString("Stopped"));
        QCOMPARE(workerAccessibleName(mainWorker(WorkerState::Waiting), {}), QString("Main agent, waiting for you"));
    }

    // ---- asking Core ------------------------------------------------------------------------------------

    void coreIsAskedOnlyWhileWatched()
    {
        StubCore core;
        WorkersController c(core.rpc());
        c.setInterval(20);
        QTest::qWait(80);
        QCOMPARE(core.asked.size(), 0);
        c.watch("s1");
        QTRY_VERIFY(core.count("sessions.workers") >= 3);
        c.watch(QString());
        const int asked = core.asked.size();
        QTest::qWait(100);
        QCOMPARE(core.asked.size(), asked);
    }

    /// A window that is out of sight asks nothing; coming back keeps what the owner did with the picture.
    void aHiddenWindowAsksNothingAndKeepsTheView()
    {
        StubCore core;
        WorkersController c(core.rpc());
        c.setInterval(20);
        c.watch("s1");
        c.setViewSize(719, 600);
        c.zoomStep(1.25);
        c.setPaused(true);
        const int asked = core.asked.size();
        QTest::qWait(100);
        QCOMPARE(core.asked.size(), asked);
        c.setPaused(false);
        QCOMPARE(core.asked.size(), asked + 1);
        QCOMPARE(c.scale(), 1.25);
    }

    void anUnchangedAnswerLaysOutAndRedrawsNothing()
    {
        StubCore core;
        WorkersController c(core.rpc());
        c.setInterval(20);
        c.setClock([] { return QDateTime::fromString("2026-12-23T10:01:00Z", Qt::ISODate); });
        c.watch("s1");
        QCOMPARE(c.phase(), QString("loaded"));
        QCOMPARE(c.boxes()->rowCount(), 2);
        QCOMPARE(c.layoutsMade(), 1);
        QSignalSpy layout(&c, &WorkersController::layoutChanged), changed(c.boxes(), &QAbstractItemModel::dataChanged),
            inserted(c.boxes(), &QAbstractItemModel::rowsInserted), removed(c.boxes(), &QAbstractItemModel::rowsRemoved),
            reset(c.boxes(), &QAbstractItemModel::modelReset), view(&c, &WorkersController::viewportChanged), phase(&c, &WorkersController::phaseChanged);
        const int asked = core.count("sessions.workers");
        QTRY_VERIFY(core.count("sessions.workers") >= asked + 3);
        QCOMPARE(c.layoutsMade(), 1);
        QCOMPARE(layout.count() + changed.count() + inserted.count() + removed.count() + reset.count() + view.count() + phase.count(), 0);

        // A change is laid out once and updates the boxes in place.
        core.answer["workers"] = QJsonArray{json("main", "running"), json("a", "done"), json("b", "running")};
        QTRY_COMPARE(c.boxes()->rowCount(), 3);
        QCOMPARE(c.layoutsMade(), 2);
        QCOMPARE(inserted.count(), 1);
        QCOMPARE(removed.count() + reset.count(), 0);
    }

    void theTimeOfARunningBoxMovesOnWithoutAnotherLayout()
    {
        StubCore core;
        WorkersController c(core.rpc());
        QDateTime now = QDateTime::fromString("2026-12-23T10:00:40Z", Qt::ISODate);
        c.setClock([&] { return now; });
        c.watch("s1");
        const QModelIndex main = c.boxes()->index(0);
        const int role = c.boxes()->roleNames().key("subtitle");
        QCOMPARE(c.boxes()->data(main, role).toString(), QString("Sonnet 5.6 \u00b7 39s"));
        QSignalSpy changed(c.boxes(), &QAbstractItemModel::dataChanged);
        now = now.addSecs(5);
        QTRY_VERIFY(changed.count() >= 1); // once a second
        QCOMPARE(c.boxes()->data(main, role).toString(), QString("Sonnet 5.6 \u00b7 44s"));
        QCOMPARE(c.layoutsMade(), 1);
    }

    void unsupportedLogsAnOldCoreAndAFailureAreSaid()
    {
        StubCore core;
        core.answer = {{"supported", false}, {"workers", QJsonArray()}};
        WorkersController unsupported(core.rpc());
        unsupported.watch("s1");
        QCOMPARE(unsupported.phase(), QString("unsupported"));

        StubCore old;
        old.error = error_code::MethodNotFound;
        WorkersController tooOld(old.rpc());
        tooOld.setInterval(20);
        tooOld.watch("s1");
        QCOMPARE(tooOld.phase(), QString("coreTooOld"));
        QTest::qWait(100);
        QCOMPARE(old.asked.size(), 1); // it will not learn the call by being asked again

        StubCore failing;
        WorkersController c(failing.rpc());
        c.setInterval(20);
        failing.error = error_code::Internal;
        c.watch("s1");
        QCOMPARE(c.phase(), QString("failed"));
        QCOMPARE(c.error(), QString("boom"));
        failing.error.reset();
        QTRY_COMPARE(c.phase(), QString("loaded"));
        failing.error = error_code::Internal; // the picture there is stays
        QTest::qWait(100);
        QCOMPARE(c.phase(), QString("loaded"));
        QCOMPARE(c.boxes()->rowCount(), 2);
    }

    void aWorkerOfAnUnknownKindIsLeftOutNotThePicture()
    {
        StubCore core;
        auto odd = json("odd", "running");
        odd["state"] = "sleeping";
        core.answer["workers"] = QJsonArray{json("main", "running"), odd, json("a", "done")};
        WorkersController c(core.rpc());
        c.watch("s1");
        QCOMPARE(c.boxes()->rowCount(), 2);
    }

    /// Ids come from logs: one may be the same as the id of a "+N finished" box.
    void aWorkerNamedLikeAFoldBoxDoesNoHarm()
    {
        StubCore core;
        QJsonArray all{json("main", "running"), json("finished:main", "running")};
        for (int i = 1; i <= 30; ++i) all << json(QString("w%1").arg(i), "done");
        core.answer["workers"] = all;
        WorkersController c(core.rpc());
        c.watch("s1");
        QCOMPARE(c.boxes()->rowCount(), c.layout().boxes.size());
        core.answer["workers"] = QJsonArray{json("main", "running"), json("finished:main", "running")};
        c.refresh();
        QCOMPARE(c.boxes()->rowCount(), 2);
        core.answer["workers"] = all;
        c.refresh();
        QCOMPARE(c.boxes()->rowCount(), c.layout().boxes.size());
    }

    void aSelectedBoxTellsItsTaskAndSteps()
    {
        StubCore core;
        WorkersController c(core.rpc());
        c.watch("s1");
        c.select("a");
        QCOMPARE(core.count("sessions.worker"), 1);
        QCOMPARE(core.asked.last(), QString("sessions.worker s1 a"));
        QCOMPARE(c.selected(), QString("a"));
        QCOMPARE(c.selectedWorker().value("title").toString(), QString("Job a"));
        QCOMPARE(c.detail().value("task").toString(), QString("Do it"));
        QCOMPARE(c.detail().value("steps").toList().size(), 1);
        c.select(QString());
        QVERIFY(c.selectedWorker().isEmpty());
        QVERIFY(c.detail().isEmpty());
    }

    void anotherAgentStartsFromNothingAndAHeldViewStaysCentred()
    {
        StubCore core;
        WorkersController c(core.rpc());
        c.watch("s1");
        c.setViewSize(719, 600);
        c.select("a");
        c.zoomStep(1.25);
        QCOMPARE(c.scale(), 1.25);
        const QPointF before = c.offset();
        c.setViewSize(1019, 600); // the panel is filled
        QCOMPARE(c.offset(), before + QPointF(150, 0));
        c.fitAll();
        QCOMPARE(c.scale(), 1.0);
        core.answer["workers"] = QJsonArray{json("main", "running")};
        c.watch("s2");
        QVERIFY(c.selected().isEmpty());
        QVERIFY(c.alone());
        QCOMPARE(c.boxes()->rowCount(), 1);
    }

    /// The bytes of a thousand workers, as they come from Core, to boxes: what the window has to wait for.
    void readingAndLayingOutAThousandWorkersIsQuick()
    {
        StubCore core;
        QJsonArray all{json("main", "running")};
        for (int i = 1; i < 1000; ++i) all << json(QString("w%1").arg(i), i % 250 == 0 ? "running" : "done");
        const QByteArray bytes = QJsonDocument(QJsonObject{{"supported", true}, {"workers", all}}).toJson(QJsonDocument::Compact);
        QElapsedTimer clock;
        clock.start();
        core.answer = QJsonDocument::fromJson(bytes).object();
        WorkersController c(core.rpc());
        c.watch("s1");
        const qint64 first = clock.nsecsElapsed() / 1000;
        core.answer = QJsonDocument::fromJson(bytes).object();
        clock.restart();
        c.refresh();
        const qint64 same = clock.nsecsElapsed() / 1000;
        qInfo() << bytes.size() << "bytes of 1000 workers: decoded and shown in" << first << "us; the same answer again in" << same << "us";
        QVERIFY(first < 100000);
        QVERIFY(same < 20000);
        QCOMPARE(c.layoutsMade(), 1);
    }
};

QTEST_GUILESS_MAIN(TstWorkers)
#include "tst_workers.moc"
