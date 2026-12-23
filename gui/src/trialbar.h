#pragma once
// Trial controls: back to stock unless the new setting is kept.
#include <QFrame>
#include <functional>

class QCheckBox;
class QLabel;
class QPushButton;
class QTimer;

class TrialBar : public QFrame {
    Q_OBJECT
public:
    /// `key`: gui.ini key for the "Trial apply" tick (e.g. "nvidia/trial").
    explicit TrialBar(const QString &key, QWidget *parent = nullptr);
    bool wanted() const;
    bool running() const;
    /// Starts the countdown if trial apply is ticked; `revert` runs on time-out or "Revert now".
    void offer(std::function<void()> revert);
    /// Starts the countdown whether or not the tick is set (a revert that failed is tried again).
    void arm(std::function<void()> revert);
    /// The tab applied or reset something else meanwhile: the trial is over (no revert).
    void cancel();
    /// Monotonic milliseconds including suspend (CLOCK_BOOTTIME). Tests replace it with a fake clock.
    static void setClockForTest(std::function<qint64()> clock);
    static qint64 nowMs();

private:
    void finish(bool keep);
    void updateCountdown();
    void endCountdown();
    QString key_;
    QCheckBox *on_;
    QLabel *text_;
    QPushButton *keep_, *revert_;
    QTimer *timer_;
    int left_ = 0;  // fallback countdown when CLOCK_BOOTTIME is unavailable
    qint64 deadlineMs_ = 0;  // CLOCK_BOOTTIME, so a stalled GUI or a suspend cannot stretch the trial
    std::function<void()> revertFn_;
};
