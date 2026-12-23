#pragma once
// GPU Test: runs `nvcurve-gpustress` as the user (the VRAM test after a memory clock offset change, the core
// test after a core curve change), counts the GPU's Xid errors in the kernel log meanwhile, and keeps each
// result with the GPU curve state in effect (gpustress.h has the logic and the record).
#include "gpustress.h"

#include <QElapsedTimer>
#include <QJsonObject>
#include <QWidget>
#include <functional>

class QComboBox;
class QLabel;
class QProcess;
class QPushButton;
class QSpinBox;
class QTimer;
class QTreeWidget;

class GpuStressBox : public QWidget {
    Q_OBJECT
public:
    GpuStressBox(std::function<bool()> canStart, std::function<QJsonObject(const QString &)> curveFor, QWidget *parent = nullptr);
    ~GpuStressBox() override;
    bool operationActive() const { return proc_ || settling_; }
    /// The page is shown. `blocked`: the GPU is not usable, so the tool is not run and the test is not offered.
    /// `asleep`: usable, but listing would wake it, so it waits for a click.
    void refresh(bool blocked, bool asleep = false);

Q_SIGNALS:
    /// "Find GPUs": list them although that wakes a sleeping one.
    void probeRequested();

private:
    void loadDevices();
    void showDevices();
    void start();
    void launch(const gpustress::Plan &p, gpustress::Mode m, int seconds);
    void readOutput();
    void openKernelLog();
    int kernelFaults();
    void finished(int exitCode, bool crashed);
    void conclude(int exitCode, bool crashed, qint64 seconds);
    void tick();
    void fill();
    void setIdle(bool idle);
    void note(const QString &text, const char *color);

    std::function<bool()> canStart_;
    std::function<QJsonObject(const QString &)> curveFor_;  // GPU (PCI address) -> curvestate::record
    QString program_;
    QComboBox *device_ = nullptr, *mode_ = nullptr, *minutes_ = nullptr;
    QSpinBox *percent_ = nullptr;
    QLabel *percentLabel_ = nullptr, *status_ = nullptr, *klogNote_ = nullptr;
    QPushButton *run_ = nullptr;
    QTreeWidget *results_ = nullptr;
    QProcess *proc_ = nullptr, *listProc_ = nullptr;
    QTimer *ticker_ = nullptr;
    QElapsedTimer elapsed_;
    QByteArray partial_;
    gpustress::Run run_state_;
    QList<gpustress::Device> devices_;
    QString pci_, deviceName_;
    QJsonObject curveRecord_;  // curvestate::record at the start
    gpustress::Mode runMode_ = gpustress::Mode::Vram;
    int seconds_ = 0, faults_ = 0, kmsg_ = -1;
    bool cancelled_ = false, blocked_ = false, settling_ = false;
};
