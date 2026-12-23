#pragma once
// Unlock PIN (src/unlock.rs). The root helper refuses to write new values unless this window was unlocked with the user's 4-digit PIN. The PIN is checked by root
// ("unlock"); this object only keeps what the window shows and asks for it.
//
//   locked   -> the lock button asks for the PIN; no PIN yet: set one first
//               (nvcurve-pin-helper, the administrator password).
//   unlocked -> closing the window or leaving it idle for 10 minutes locks it.
#include <QObject>
#include <QString>
#include <QTimer>

class QWidget;

namespace unlock {

/// Other programs of the same user can no longer attach to this process (ptrace) or read its memory, and no
/// core dump keeps what was typed: the unlocked window holds the PIN grant (unlock.rs). Idempotent. main()
/// calls it at start.
void sealProcess();

class Manager : public QObject {
    Q_OBJECT
public:
    static Manager &instance();
    bool unlocked() const { return unlocked_; }
    /// Capture before showing a confirmation. A lock followed by a new unlock invalidates it.
    quint64 writeSession() const { return unlocked_ ? session_ : 0; }
    bool canWrite(quint64 session) const { return session && session == writeSession(); }
    /// Asks for the PIN (or for a new one when none is set) and unlocks.
    void requestUnlock(QWidget *parent);
    void lock();
    /// Sets a new PIN (administrator password), then unlocks with it.
    void changePin(QWidget *parent);

Q_SIGNALS:
    void changed(bool unlocked);

private:
    Manager();
    bool eventFilter(QObject *receiver, QEvent *event) override;
    void askPin(QWidget *parent, const QString &note);
    void setNewPin(QWidget *parent);
    void submitPin(QWidget *parent, const QString &pin, bool retryWrongPin);
    void revokeGrant();
    void setUnlocked(bool on);
    QTimer idleTimer_;
    quint64 session_ = 0;
    bool unlocked_ = false;
    bool busy_ = false;
    bool revoking_ = false;
    bool hiddenDuringUnlock_ = false;
};

}  // namespace unlock
