// Google Calendar (docs/api.md "Calendar and held notifications"): one model for the card in Settings and for the row
// above the Inbox. A meeting's title is a stranger's text; whoever shows it shows it as plain text.
#pragma once

#include <QDateTime>
#include <QJsonObject>
#include <QList>
#include <QObject>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <memory>
#include <optional>

#include "hold.h"

namespace sy {

class OneShotCall;
class SignInLink;

struct CalendarEntry {
    QString id, name;
    bool primary = false, on = false;
};
struct CalendarAccount {
    QString account, state, problem;
    QList<CalendarEntry> calendars;
};
struct CalendarAccounts {
    QString clientId, signInState, signInProblem;
    QList<CalendarAccount> accounts;
    static CalendarAccounts fromJson(const QJsonObject &o);
};
struct CalendarNow {
    struct Next {
        QString title, joinUrl;
        QDateTime start, end;
    };
    struct Meeting {
        QString title;
        QDateTime until;
    };
    std::optional<Next> next;
    std::optional<Meeting> meeting;
    QString problem;
    static CalendarNow fromJson(const QJsonObject &o);
};

/// The one row above the Inbox; `action` is release, settings, join or nothing. No text: no row.
struct RowText {
    QString text, button, action;
};
RowText rowText(const CalendarNow &now, const HoldState &hold, const QDateTime &clock);

/// Whether the app may open this address of a sign-in: Google's, or the stand-in on this computer.
bool mayOpenSignIn(const QString &url);

class Calendar : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(QString clientId READ clientId NOTIFY changed)
    Q_PROPERTY(bool connected READ connected NOTIFY changed)
    Q_PROPERTY(QVariantList accounts READ accounts NOTIFY changed)
    Q_PROPERTY(bool waiting READ waiting NOTIFY changed)
    Q_PROPERTY(bool cancellable READ cancellable NOTIFY changed)
    Q_PROPERTY(QString signInProblem READ signInProblem NOTIFY changed)
    Q_PROPERTY(QString failure READ failure NOTIFY changed)
    Q_PROPERTY(bool saving READ saving NOTIFY changed)
    Q_PROPERTY(QVariantMap switches READ switches NOTIFY changed)
    Q_PROPERTY(QVariantMap row READ row NOTIFY rowChanged)
public:
    using Call = Hold::Call;
    Calendar(Call call, std::function<QString()> socketPath, Hold *hold, QObject *parent = nullptr);
    ~Calendar() override;

    /// The capability `calendar`; asks anew each time it is there.
    void setSupported(bool supported);
    /// `calendar.accounts` and `calendar.now`.
    Q_INVOKABLE void refresh();
    /// `Settings.calendar` as Core has it.
    void setSettings(const QJsonObject &calendar);

    /// The secret is sent once and kept nowhere.
    Q_INVOKABLE void setClient(const QString &id, const QString &secret);
    Q_INVOKABLE void disconnectCalendar();
    Q_INVOKABLE void signIn();
    Q_INVOKABLE void cancelSignIn();
    Q_INVOKABLE void removeAccount(const QString &account);
    Q_INVOKABLE void setCalendarOn(const QString &account, const QString &id, bool on);
    /// `name`: hold, without_guests, focus_time or before.
    Q_INVOKABLE void setSwitch(const QString &name, bool on);
    /// The button of the row, but for "Settings", which the page handles.
    Q_INVOKABLE void actOnRow();

    bool supported() const { return m_supported; }
    QString clientId() const { return m_accounts.clientId; }
    bool connected() const;
    QVariantList accounts() const;
    bool waiting() const;
    bool cancellable() const { return m_link != nullptr; }
    QString signInProblem() const { return m_accounts.signInState == QLatin1String("failed") ? m_accounts.signInProblem : QString(); }
    QString failure() const { return m_failure; }
    bool saving() const { return m_sending != nullptr; }
    QVariantMap switches() const;
    QVariantMap row() const { return m_row; }

    /// For the tests: the app's own clock, and how often the row is chosen again.
    void setClock(std::function<QDateTime()> clock, int everyMs);

signals:
    void changed();
    void rowChanged();
    void clientSaved();
    void openRequested(const QString &url);

private:
    using Edit = std::function<void(QJsonObject &)>;
    void sendClient(const QString &id, const QString &secret);
    void dropLink();
    void edit(const Edit &change);
    void save();
    QJsonObject setting() const;
    void chooseRow();

    Call m_call;
    std::function<QString()> m_socketPath;
    Hold *m_hold;
    bool m_supported = false;
    CalendarAccounts m_accounts;
    CalendarNow m_now;
    QString m_failure;
    QVariantMap m_row;
    QTimer m_timer;
    std::function<QDateTime()> m_clock = [] { return QDateTime::currentDateTimeUtc(); };

    // Listing: one at a time.
    int m_asking = 0;
    bool m_again = false;
    quint64 m_listing = 0; // the number of the last one asked

    // The sign-in's own connection.
    std::unique_ptr<SignInLink> m_link;
    quint64 m_answeredAt = 0; // only a listing asked after the answer says that the sign-in ended
    bool m_answered = false;

    std::unique_ptr<OneShotCall> m_sending; // calendar.set_client

    QJsonObject m_stored;  // Settings.calendar as Core has it
    QList<Edit> m_edits;   // what the owner switched and Core has not stored yet
    qsizetype m_inFlight = 0;
};

} // namespace sy
