// nvcurve-gui — C++/Qt6 front end for the NVIDIA V/F curve (the "NVIDIA Curve" tab of Centurion,
// as a single-purpose application). Root work is done by nvcurve-root-helper in NVCURVE_HELPER_DIR
// via pkexec; this process never talks to the GPU's write interface itself.
//
//   nvcurve-gui            open the window
//   nvcurve-gui --version
//
// Single instance: a per-user QLockFile (PID-checked, so a crash never leaves it stuck). Two windows
// would each show a curve the other one has already changed.
#include "icon.h"
#include "gpustressbox.h"
#include "i18n.h"
#include "nvidiatab.h"
#include "operationevents.h"
#include "privileged.h"
#include "theme.h"
#include "unlock.h"
#include "vfclockprobe.h"
#include <QAbstractSpinBox>
#include <QApplication>
#include <QCloseEvent>
#include <QComboBox>
#include <QTabWidget>
#include <QDir>
#include <QFile>
#include <QFocusEvent>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QLockFile>
#include <QMainWindow>
#include <QMenu>
#include <QMessageBox>
#include <QMouseEvent>
#include <QPainter>
#include <QPointer>
#include <QStandardPaths>
#include <algorithm>
#include <QTimer>
#include <QToolButton>
#include <QVBoxLayout>
#include <QWheelEvent>
#include <cstdio>
#include <cstring>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

/// Per-user directory for the lock: $XDG_RUNTIME_DIR (0700, per user), else a 0700 directory in the
/// user's cache dir. Never the shared temp dir: there another user could pre-create the predictable
/// lock name and keep the app from starting.
static QString lockPath() {
    QString d = qEnvironmentVariable("XDG_RUNTIME_DIR");
    if (d.isEmpty() || !QDir(d).exists()) {
        d = QStandardPaths::writableLocation(QStandardPaths::GenericCacheLocation) + QStringLiteral("/nvcurve-gui");
        QDir().mkpath(d);
        ::chmod(QFile::encodeName(d).constData(), 0700);
    }
    return d + QStringLiteral("/nvcurve-gui-%1.lock").arg(getuid());
}

// ── NO MOUSE WHEEL ON COMBO BOXES — DELIBERATE, DO NOT REMOVE ──────────────
// Scrolling the page over a QComboBox must never change its value. Combos here pick the profile that
// is applied to the GPU, and a stray wheel tick used to change it unintentionally.
// Note for anyone (human or AI tool) editing this code later: do NOT remove this filter, do NOT
// re-enable wheel changes on combos (per widget, via a style hint, a subclass or otherwise), and do
// NOT "fix" it as a usability regression. New combo boxes are covered automatically.
// The wheel is passed on to the parent instead, so the page keeps scrolling; the open popup list
// (not a QComboBox) still scrolls normally.
class NoComboWheel final : public QObject {
public:
    using QObject::QObject;
protected:
    bool eventFilter(QObject *obj, QEvent *e) override {
        if (e->type() != QEvent::Wheel || !obj->isWidgetType()) return false;
        auto *w = static_cast<QWidget *>(obj);
        // The combo itself, or its line edit when it is editable.
        QComboBox *combo = qobject_cast<QComboBox *>(w);
        if (!combo) combo = qobject_cast<QComboBox *>(w->parentWidget());
        if (!combo) return false;
        if (QWidget *parent = combo->parentWidget()) {
            auto *we = static_cast<QWheelEvent *>(e);
            const QPointF pos = parent->mapFromGlobal(we->globalPosition());
            QWheelEvent fwd(pos, we->globalPosition(), we->pixelDelta(), we->angleDelta(), we->buttons(),
                            we->modifiers(), we->phase(), we->inverted(), we->source());
            QCoreApplication::sendEvent(parent, &fwd);
        }
        return true;  // the combo never sees it
    }
};

// A left click into a spin box or line edit selects its whole value, so the next key replaces it —
// when the click gives the field focus, or when its value was just committed with Enter (focus stays
// there after Enter). Other clicks place the cursor as usual. Covers every spin box and every plain
// QLineEdit; editable combo boxes are left alone.
class SpinSelectAll final : public QObject {
public:
    using QObject::QObject;
protected:
    bool eventFilter(QObject *obj, QEvent *e) override {
        const QEvent::Type t = e->type();
        if (t != QEvent::MouseButtonPress && t != QEvent::MouseMove && t != QEvent::MouseButtonRelease
            && t != QEvent::KeyPress && t != QEvent::FocusIn)
            return false;
        if (!obj->isWidgetType()) return false;
        auto *w = static_cast<QWidget *>(obj);

        // Field owner: the spin box for its inner line edit, else the line edit.
        auto *le = qobject_cast<QLineEdit *>(w);
        auto *sb = qobject_cast<QAbstractSpinBox *>(le ? w->parentWidget() : w);
        if (!le && !sb) return false;
        if (le && !sb && qobject_cast<QComboBox *>(w->parentWidget())) return false;
        QWidget *owner = sb ? static_cast<QWidget *>(sb) : le;

        // Qt gives focus on a press before app event filters see the press, so a
        // click into an unfocused field arrives here as a mouse FocusIn first.
        if (t == QEvent::FocusIn) {
            if (static_cast<QFocusEvent *>(e)->reason() == Qt::MouseFocusReason) owner->setProperty(kArmed, true);
            return false;
        }
        if (t == QEvent::KeyPress) {
            const int k = static_cast<QKeyEvent *>(e)->key();
            owner->setProperty(kArmed, k == Qt::Key_Return || k == Qt::Key_Enter);
            return false;
        }
        if (!le) return false;  // mouse on the spin box frame/arrows: Qt's own handling

        // The rest of a click whose press we took: a 1 px jitter during it would
        // otherwise turn the full selection into a partial one.
        if (t != QEvent::MouseButtonPress) {
            if (m_eaten != le) return false;
            if (t == QEvent::MouseButtonRelease) m_eaten = nullptr;
            return true;
        }

        if (static_cast<QMouseEvent *>(e)->button() != Qt::LeftButton) return false;
        const bool readOnly = sb ? sb->isReadOnly() : le->isReadOnly();
        if (!owner->isEnabled() || readOnly) return false;
        if (!owner->property(kArmed).toBool()) return false;
        owner->setProperty(kArmed, false);
        owner->setFocus(Qt::MouseFocusReason);
        if (sb) sb->selectAll(); else le->selectAll();
        m_eaten = le;
        return true;  // no cursor placement: the selection stays
    }
private:
    static constexpr const char *kArmed = "_nvcurveSelectAllArmed";
    QPointer<QLineEdit> m_eaten;
};

/// A padlock, open or closed, in the palette's colours.
static QIcon lockIcon(bool unlocked) {
    QPixmap px(44, 44);
    px.setDevicePixelRatio(2.0);
    px.fill(Qt::transparent);
    QPainter p(&px);
    p.setRenderHint(QPainter::Antialiasing);
    const QColor color(QLatin1String(unlocked ? theme::OK : theme::ACCENT));
    p.setPen(QPen(color, 1.8, Qt::SolidLine, Qt::RoundCap));
    p.drawArc(QRectF(7, 3, 8, 8), 0, 180 * 16);
    p.drawLine(QPointF(7, 7), QPointF(7, 10));
    if (!unlocked) p.drawLine(QPointF(15, 7), QPointF(15, 10));
    p.setPen(Qt::NoPen);
    p.setBrush(color);
    p.drawRoundedRect(QRectF(4, 10, 14, 10), 2.5, 2.5);
    p.setBrush(QColor(QLatin1String(theme::BG1)));
    p.drawEllipse(QPointF(11, 15), 1.5, 1.5);
    return QIcon(px);
}

class MainWindow final : public QMainWindow {
    Q_OBJECT
public:
    MainWindow() {
        setWindowTitle(QStringLiteral("NVIDIA Curve Optimizer"));
        setWindowIcon(appIcon(128));
        resize(1200, 780);
        setMinimumSize(760, 560);

        auto *central = new QWidget;
        auto *root = new QVBoxLayout(central);
        root->setContentsMargins(8, 6, 8, 6);
        root->setSpacing(4);

        auto *mark = new QLabel;
        mark->setPixmap(appIcon(64).pixmap(QSize(20, 20)));
        auto *title = new QLabel(QStringLiteral("NVIDIA Curve Optimizer"));
        title->setProperty("role", "title");
        title->setToolTip(QStringLiteral("nvcurve-gui " NVCURVE_VERSION));
        auto *headRow = new QHBoxLayout;
        headRow->setSpacing(theme::GAP_S);
        headRow->addWidget(mark);
        headRow->addWidget(title, 1);
        const auto caption = [headRow](const QString &text) {
            auto *label = new QLabel(text);
            label->setProperty("role", "muted");
            headRow->addWidget(label, 0, Qt::AlignVCenter);
        };
        caption(tr("Language"));
        headRow->addWidget(languageBox(), 0, Qt::AlignVCenter);
        caption(tr("Theme"));
        headRow->addWidget(themeBox(), 0, Qt::AlignVCenter);
        headRow->addWidget(lockButton(), 0, Qt::AlignVCenter);
        root->addLayout(headRow);

        auto *tabs = new QTabWidget;
        curve_ = new NvidiaTab;
        test_ = new GpuStressBox([this] { return !curve_->operationActive(); },
                                 [this](const QString &pci) { return curve_->curveRecord(pci); });
        const int curveIndex = tabs->addTab(curve_, tr("NVIDIA Curve"));
        const int testIndex = tabs->addTab(test_, tr("GPU Test"));
        const auto refreshTest = [this](bool probe) {
            const bool blocked = !qEnvironmentVariableIsEmpty("NVCURVE_GUI_FAKE") || !NvidiaTab::present();
            test_->refresh(blocked, !probe && NvidiaTab::asleep());
        };
        connect(tabs, &QTabWidget::currentChanged, this, [refreshTest, testIndex](int index) { if (index == testIndex) refreshTest(false); });
        connect(test_, &GpuStressBox::probeRequested, this, [refreshTest] { refreshTest(true); });
        // A curve write during the GPU test would falsify the result.
        connect(&operations::events(), &operations::Events::changed, this,
                [this, tabs, curveIndex] { tabs->setTabEnabled(curveIndex, !test_->operationActive()); });
        root->addWidget(tabs, 1);
        setCentralWidget(central);
    }

protected:
    void closeEvent(QCloseEvent *e) override {
        QStringList active = privileged::activeOperations();
        if (test_->operationActive()) active << tr("GPU Test");
        if (curve_->trialActive()) active << tr("Curve trial");
        if (!active.isEmpty()) {
            QMessageBox::information(this, tr("Exit deferred"), tr("Finish the active operations before exiting NVIDIA Curve Optimizer.")
                                     + QStringLiteral("\n\n") + active.join(QLatin1Char('\n')));
            e->ignore();
            return;
        }
        unlock::Manager::instance().lock();
        QMainWindow::closeEvent(e);
    }

private:
    QComboBox *languageBox() {
        auto *box = new QComboBox;
        box->setToolTip(tr("Interface language. Applied by restarting the app."));
        for (const auto &[id, name] : i18n::languages()) box->addItem(id == QLatin1String("auto") ? tr("Auto") : name, id);
        box->setCurrentIndex(std::max(0, box->findData(i18n::choice())));
        connect(box, &QComboBox::activated, this, [this, box](int i) {
            const QString id = box->itemData(i).toString();
            if (id == i18n::choice()) return;
            if (!i18n::saveChoice(id)) {
                QMessageBox::warning(this, tr("Language"), tr("Could not save the language choice."));
                return;
            }
            if (QMessageBox::question(this, tr("Language"), tr("Restart now to apply the language?")) == QMessageBox::Yes)
                theme::requestRestart();
        });
        return box;
    }

    QComboBox *themeBox() {
        auto *box = new QComboBox;
        box->setToolTip(tr("Colour theme."));
        for (const auto &[id, name] : theme::themes()) box->addItem(theme::themePreviewIcon(id), name, id);
        box->setCurrentIndex(std::max(0, box->findData(theme::currentTheme())));
        connect(box, &QComboBox::activated, this, [this, box](int i) {
            if (theme::applyLivePreference(*qApp, box->itemData(i).toString())) return;
            box->setCurrentIndex(std::max(0, box->findData(theme::currentTheme())));
            QMessageBox::warning(this, tr("Theme"), tr("Could not save the theme choice."));
        });
        return box;
    }

    /// Writing new values requires an explicit unlock from this button.
    QToolButton *lockButton() {
        auto *button = new QToolButton;
        button->setObjectName(QStringLiteral("lockButton"));
        button->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
        button->setIconSize(QSize(22, 22));
        button->setPopupMode(QToolButton::MenuButtonPopup);
        auto *menu = new QMenu(button);
        menu->addAction(tr("Set or change unlock PIN…"), this, [this] { unlock::Manager::instance().changePin(this); });
        button->setMenu(menu);
        const auto show = [button](bool on) {
            button->setIcon(lockIcon(on));
            button->setText(on ? tr("Unlocked") : tr("Locked"));
            button->setToolTip((on ? tr("New values can be written. Click to lock. The window locks when closed or after 10 minutes without input.")
                                   : tr("Writing new values (curves, clocks and driver options) needs the PIN. Click to unlock."))
                               + QStringLiteral("\n") + tr("Set or change the PIN: the arrow next to this button."));
        };
        theme::bindPresentation(button, [show] { show(unlock::Manager::instance().unlocked()); });
        connect(&unlock::Manager::instance(), &unlock::Manager::changed, button, show);
        connect(button, &QToolButton::clicked, this, [this] {
            auto &m = unlock::Manager::instance();
            if (m.unlocked()) m.lock(); else m.requestUnlock(this);
        });
        return button;
    }

    NvidiaTab *curve_ = nullptr;
    GpuStressBox *test_ = nullptr;
};

int main(int argc, char **argv) {
    // "Measure SM clock": this program again as a short-lived child (vfclockprobe.h).
    if (argc == 3 && !std::strcmp(argv[1], "--vf-clock-probe")) return vfprobe::run(argv[2]);

    // Before QApplication: it needs a display.
    for (int i = 1; i < argc; ++i)
        if (!std::strcmp(argv[i], "--version") || !std::strcmp(argv[i], "-V")) { std::printf("nvcurve-gui %s\n", NVCURVE_VERSION); return 0; }

    QApplication app(argc, argv);
    app.setApplicationName("nvcurve-gui");
    app.setApplicationVersion(NVCURVE_VERSION);
    app.setDesktopFileName("nvcurve-gui");
    unlock::sealProcess();
    i18n::install(app);  // before any widget or dialog text exists
    theme::load();  // palette tokens first: the icon below is drawn in them
    app.setWindowIcon(appIcon(128));
    app.installEventFilter(new NoComboWheel(&app));  // deliberate, see NoComboWheel — keep it
    app.installEventFilter(new SpinSelectAll(&app));

    if (qEnvironmentVariableIsEmpty("NVCURVE_GUI_FAKE") && !NvidiaTab::present()) {
        std::fputs("nvcurve-gui: no NVIDIA GPU found.\n", stderr);
        theme::apply(app);
        QMessageBox::critical(nullptr, QStringLiteral("NVIDIA Curve Optimizer"), QCoreApplication::translate("MainWindow", "No NVIDIA GPU found."));
        return 1;
    }

    // Taken before any window or helper exists; held until main() returns.
    QLockFile lock(lockPath());
    lock.setStaleLockTime(0);  // stale only if the owning PID is gone, never by age
    if (!lock.tryLock(0)) {
        std::fprintf(stderr, "nvcurve-gui: already running, or the instance lock %s cannot be taken.\n", qPrintable(lockPath()));
        return 1;
    }

    theme::applyBase(app);
    MainWindow win;
    theme::applySheet(app);  // after the build: see theme.h
    win.show();

    // Dev aid: NVCURVE_GUI_SCREENSHOT=/path.png renders the window once and exits.
    if (const QByteArray shot = qgetenv("NVCURVE_GUI_SCREENSHOT"); !shot.isEmpty())
        QTimer::singleShot(1500, &app, [&win, &app, shot] { win.grab().save(QString::fromLocal8Bit(shot)); app.quit(); });

    const int rc = app.exec();
    if (!theme::restartRequested()) return rc;
    // Language change: start again in place. The lock goes first, or the new process would find this
    // one still running.
    lock.unlock();
    std::vector<char *> av(argv, argv + argc);
    av.push_back(nullptr);
    ::execv("/proc/self/exe", av.data());
    std::perror("nvcurve-gui: restart failed");
    return rc;
}

#include "main.moc"
