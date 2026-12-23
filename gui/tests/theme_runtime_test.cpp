// Isolated offscreen presentation and settings; no hardware access or real user config writes.
#include "../src/theme.h"
#include <QApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QEvent>
#include <QLabel>
#include <QLineEdit>
#include <QFile>
#include <QSaveFile>
#include <QSettings>
#include <QTemporaryDir>
#include <QThread>
#include <QByteArray>
#include <cstdio>
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "Failed: %s\n", #x); return 1; } } while (false)
class StyleProbe final : public QLabel {
public:
    using QLabel::QLabel;
    int changes = 0;
protected:
    void changeEvent(QEvent *event) override {
        if (event->type() == QEvent::StyleChange) ++changes;
        QLabel::changeEvent(event);
    }
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    QTemporaryDir tmp;
    CHECK(tmp.isValid());
    QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, tmp.path());
    theme::load();
    const auto put = [](const char *key, const QVariant &value) {
        QSettings s(QSettings::IniFormat, QSettings::UserScope, QStringLiteral("nvcurve-gui"), QStringLiteral("gui"));
        s.setValue(QLatin1String(key), value);
    };
    // Preferences without a control in the window: read from gui.ini, bad values ignored.
    const auto compact = [&] { theme::applySheet(app); return app.styleSheet().contains(QStringLiteral("QHeaderView::section { padding: 3px 5px; }")); };
    CHECK(!compact());
    put("ui/compact_density", true); CHECK(!compact());
    theme::load(); CHECK(compact());
    put("ui/compact_density", false); theme::load(); CHECK(!compact());
    CHECK(theme::typographyPreference().points == theme::FONT_PT);
    put("ui/typography/v1", QStringList{{}, {}, QStringLiteral("100")});
    CHECK(theme::typographyPreference().points == theme::FONT_PT);
    put("ui/typography/v1", QStringList{QStringLiteral("bad;family"), {}, QStringLiteral("10")});
    CHECK(theme::typographyPreference().points == theme::FONT_PT);
    put("ui/typography/v1", QStringList{QStringLiteral("Missing font"), QStringLiteral("Missing fixed font"), QStringLiteral("12")});
    CHECK(theme::typographyPreference().points == 12);
    CHECK(theme::typographyPreference().numericFamily == QStringLiteral("Missing fixed font"));
    put("ui/typography/v1", QStringList{{}, {}, QString::number(theme::FONT_PT)});
    put("theme", QStringLiteral("oled-black")); theme::load();
    CHECK(QByteArray(theme::BG0) == QByteArray("#000000"));
    const auto original = theme::paletteColors(QStringLiteral("graphite"));
    CHECK(original.size() == 19);
    auto custom = original;
    custom[8] = QStringLiteral("#aabbcc");
    auto malformed = custom;
    for (const QString &bad : {custom[8] + QLatin1Char('\n'), QStringLiteral("#aabbc"), QStringLiteral("#aabbcg")}) {
        malformed[8] = bad;
        CHECK(!theme::validCustomPalette(malformed));
        put("customTheme/colors", malformed);
        CHECK(theme::paletteColors(QStringLiteral("custom")) == original);  // the fallback
    }
    put("customTheme/colors", QStringList{QStringLiteral("#ffffff")});
    CHECK(theme::paletteColors(QStringLiteral("custom")) == original);
    put("customTheme/colors", custom);
    CHECK(theme::paletteColors(QStringLiteral("custom")) == custom);
    put("theme", QStringLiteral("custom"));
    theme::load();
    CHECK(theme::currentTheme() == QStringLiteral("custom"));
    CHECK(QByteArray(theme::FG) == QByteArray("#aabbcc"));
    CHECK(theme::paletteColors(QStringLiteral("custom")) == custom);
    put("theme", QStringLiteral("graphite"));
    theme::load();
    CHECK(theme::paletteColors(theme::currentTheme()) == original);
    const char *const address = theme::FG;
    for (int i=0; i<20; ++i) {
        put("theme", i%2 ? QStringLiteral("graphite") : QStringLiteral("custom"));
        theme::load(); CHECK(theme::FG == address);
        CHECK(QByteArray(theme::FG) == (i%2 ? original[8] : custom[8]).toLatin1());
    }
    CHECK(theme::contrastRatio(QColor(Qt::black), QColor(Qt::white)) > 20.99);
    CHECK(theme::contrastRatio(QColor(Qt::black), QColor(Qt::black)) == 1.0);
    CHECK(theme::contrastChecks({}).isEmpty());
    for (const auto &entry : theme::themes()) {
        const auto checks = theme::contrastChecks(theme::paletteColors(entry.first));
        CHECK(!checks.isEmpty());
        bool selection = false, disabled = false;
        for (const auto &check : checks) {
            CHECK(check.ratio >= 1 && check.ratio <= 21.00001);
            if (check.role == QStringLiteral("Selection text")) { CHECK(check.ratio >= 4.5); selection = true; }
            if (check.exempt) disabled = true;
        }
        CHECK(selection && disabled);
    }
    auto lowContrast=original;
    for (int i : {8,9,10,11,12,13,14,15,17,18}) lowContrast[i]=lowContrast[2];
    const auto repaired=theme::repairPaletteContrast(lowContrast);
    CHECK(repaired.has_value());
    for (int i=0;i<8;++i) CHECK((*repaired)[i]==lowContrast[i]);
    CHECK((*repaired)[16]==lowContrast[16]);
    for (const auto &c:theme::contrastChecks(*repaired)) CHECK(c.exempt || c.ratio>=c.target);
    CHECK(theme::repairPaletteContrast(*repaired)==repaired);
    CHECK(!theme::repairPaletteContrast({}));
    auto impossible=lowContrast;
    impossible[0]=QStringLiteral("#ffffff"); impossible[1]=QStringLiteral("#000000"); impossible[2]=QStringLiteral("#808080");
    CHECK(!theme::repairPaletteContrast(impossible));
    for (const auto &entry:theme::themes()) {
        if (entry.first==QStringLiteral("custom")) continue;
        for(const auto &c:theme::contrastChecks(theme::paletteColors(entry.first))) CHECK(c.exempt || c.ratio>=c.target);
    }
    theme::apply(app);
    QLabel label;
    QLineEdit draft;
    draft.setText(QStringLiteral("unchanged")); draft.setSelection(1,3);
    int calls=0; int nestedRejected=0;
    theme::bindPresentation(&label,[&] {
        ++calls; theme::setSheet(&label,QStringLiteral("color:%1").arg(theme::WARN));
        if(calls>1 && !theme::applyLivePreference(app,QStringLiteral("graphite"))) ++nestedRejected;
    });
    auto settingsBytes=[&] {
        QSettings s(QSettings::IniFormat,QSettings::UserScope,QStringLiteral("nvcurve-gui"),QStringLiteral("gui"));
        QFile f(s.fileName()); return f.open(QIODevice::ReadOnly)?f.readAll():QByteArray{};
    };
    const QByteArray before=settingsBytes(); CHECK(!before.isEmpty());
    const quint64 initial=theme::revision();
    for (int i=0;i<20;++i) {
        const QString id=i%2?QStringLiteral("graphite"):QStringLiteral("pastel-mint-cream");
        CHECK(theme::applyLivePreference(app,id)); app.processEvents();
        CHECK(label.styleSheet()==QStringLiteral("color:%1").arg(theme::WARN));
        CHECK(draft.text()==QStringLiteral("unchanged") && draft.selectionStart()==1 && draft.selectedText()==QStringLiteral("nch"));
        CHECK(theme::revision()==initial+quint64(i)+1);
    }
    CHECK(calls==21 && nestedRejected==20 && before==settingsBytes());
    int deletedCalls=0;
    auto *deleted=new QLabel;
    theme::bindPresentation(deleted,[&]{++deletedCalls;}); delete deleted;
    CHECK(theme::applyLivePreference(app,QStringLiteral("oled-black")) && deletedCalls==1);
    const QByteArray oled=settingsBytes();
    CHECK(!theme::applyLivePreference(app,QStringLiteral("not-a-theme")) && oled==settingsBytes());
    CHECK(!theme::restartRequested());
    // Normal-shell preference APIs use the same snapshot as the visible palette.
    QWidget bound;
    int oldBinding=0, newBinding=0;
    theme::setLiveSheet(&bound,[&]{++oldBinding; return QStringLiteral("color:%1").arg(theme::WARN);});
    theme::setLiveSheet(&bound,[&]{++newBinding; return QStringLiteral("color:%1").arg(theme::OK);});
    const auto children=bound.children().size();
    draft.setText(QStringLiteral("draft")); draft.end(false); draft.insert(QStringLiteral(" edit"));
    CHECK(draft.isUndoAvailable());
    for(int i=0;i<20;++i) {
        const auto id=i%2?QStringLiteral("graphite"):QStringLiteral("pastel-mint-cream");
        CHECK(theme::applyLivePreference(app,id));
        CHECK(theme::currentTheme()==id);
        QSettings s(QSettings::IniFormat,QSettings::UserScope,QStringLiteral("nvcurve-gui"),QStringLiteral("gui"));
        CHECK(s.value(QStringLiteral("theme")).toString()==id);
        CHECK(bound.styleSheet()==QStringLiteral("color:%1").arg(theme::OK));
        CHECK(bound.children().size()==children && draft.text()==QStringLiteral("draft edit"));
    }
    CHECK(oldBinding==1 && newBinding==21);
    draft.undo(); CHECK(draft.text()==QStringLiteral("draft"));
    CHECK(theme::applyLivePreference(app,QStringLiteral("custom")));
    CHECK(theme::currentTheme()==QStringLiteral("custom"));
    CHECK(theme::paletteColors(QStringLiteral("custom"))==custom);
    const auto applyCustom = [&](const QStringList &colors) {
        put("customTheme/colors", colors);
        return theme::applyLivePreference(app, QStringLiteral("custom"));
    };
    // Depth used to multiply StyleChange deliveries on each switch. Check
    // work, not wall time, so this also runs on slow CI hosts.
    {
        QWidget root;
        QWidget *parent = &root;
        for (int i = 0; i < 12; ++i) parent = new QWidget(parent);
        StyleProbe leaf(parent);
        leaf.setText(QStringLiteral("nested"));
        root.show();
        app.processEvents();
        leaf.changes = 0;
        const auto previous = theme::revision();
        CHECK(applyCustom(custom));
        CHECK(leaf.changes == 0 && theme::revision() == previous);
        auto edited = custom;
        edited[8] = QStringLiteral("#fedcba");
        CHECK(applyCustom(edited));
        app.processEvents();
        CHECK(theme::revision() == previous + 1);
        CHECK(leaf.changes > 0 && leaf.changes <= 4);
        CHECK(leaf.palette().windowText().color() == QColor(edited[8]));
        CHECK(applyCustom(custom));
        CHECK(leaf.palette().windowText().color() == QColor(custom[8]));
    }
    const auto committed=settingsBytes(); const auto committedRevision=theme::revision();
    CHECK(!applyCustom(malformed)); put("customTheme/colors", custom);
    CHECK(!theme::applyLivePreference(app,QStringLiteral("not-a-theme")));
    CHECK(settingsBytes()==committed && theme::revision()==committedRevision);
    CHECK(theme::currentTheme()==QStringLiteral("custom") && QByteArray(theme::FG)==custom[8].toLatin1());
    CHECK(!theme::restartRequested());

    // An accent of the user's own: laid over every palette, readable on each, and gone without a trace.
    {
        CHECK(theme::applyLivePreference(app, QStringLiteral("graphite")));
        const auto accent = [&](const QString &color) { put("ui/accent", color); theme::load(); };
        for (const char *bad : {"red", "#12345", "#12345g", "#112233;"}) { accent(QString::fromLatin1(bad)); CHECK(theme::ACCENT == original[11]); }
        const QString gold = QStringLiteral("#e0b968");
        accent(gold);
        CHECK(theme::ACCENT == gold && theme::currentTheme() == QStringLiteral("graphite"));
        CHECK(QByteArray(theme::FG) == original[8].toLatin1() && theme::paletteColors(QStringLiteral("graphite")) == original);
        int own = 0;
        for (const auto &entry : theme::themes()) {
            const auto raw = theme::paletteColors(entry.first);
            put("theme", entry.first); theme::load();
            CHECK(theme::currentTheme() == entry.first);
            for (const char *surface : {theme::BG0, theme::BG1, theme::BG2, theme::BG3, theme::BG4, theme::WELL})
                CHECK(theme::contrastRatio(QColor(theme::ACCENT), QColor(surface)) >= 4.5);
            CHECK(theme::contrastRatio(QColor(theme::ACCENT_SOFT), QColor(theme::BG2)) >= 3.0);
            if (theme::ACCENT == raw[11]) ++own;
        }
        CHECK(own <= 1);  // the custom palette of this test may have no room for it
        put("theme", QStringLiteral("graphite")); theme::load();
        CHECK(theme::ACCENT == gold);
        accent(QString());
        CHECK(theme::ACCENT == original[11] && theme::ACCENT_SOFT == original[12]);
    }

    const QString configDir = tmp.filePath(QStringLiteral("config"));
    const QString dataDir = tmp.filePath(QStringLiteral("data"));
    CHECK(QDir().mkpath(configDir));
    CHECK(QDir().mkpath(dataDir + QStringLiteral("/color-schemes")));
    qputenv("XDG_CONFIG_HOME", QFile::encodeName(configDir));
    qputenv("XDG_CONFIG_DIRS", QFile::encodeName(configDir));
    qputenv("XDG_DATA_HOME", QFile::encodeName(dataDir));
    qputenv("XDG_DATA_DIRS", QFile::encodeName(dataDir));
    qunsetenv("KDE_FULL_SESSION");
    const QString plasma = QStringLiteral("plasma");
    const auto hasPlasma = [&] {
        for (const auto &entry : theme::themes()) if (entry.first == plasma) return true;
        return false;
    };
    qputenv("XDG_CURRENT_DESKTOP", "GNOME");
    CHECK(!hasPlasma() && !theme::applyLivePreference(app, plasma));
    qputenv("XDG_CURRENT_DESKTOP", "KDE:Plasma");
    CHECK(hasPlasma());
    const QString globals = configDir + QStringLiteral("/kdeglobals");
    const auto write = [](const QString &path, const QByteArray &contents) {
        QSaveFile file(path);
        return file.open(QIODevice::WriteOnly) && file.write(contents) == contents.size() && file.commit();
    };
    CHECK(write(dataDir + QStringLiteral("/color-schemes/TestDark.colors"),
        "[Colors:Window]\nBackgroundNormal=24,25,26\nForegroundNormal=240,241,242\n"
        "[Colors:Selection]\nBackgroundNormal=115,196,232\n"));
    CHECK(write(globals, "[General]\nColorScheme=TestDark\nAccentColor=0,0,0,0\n"));
    CHECK(theme::applyLivePreference(app, plasma));
    theme::load();
    CHECK(theme::currentTheme() == plasma);
    CHECK(QByteArray(theme::BG0) == "#18191a" && QByteArray(theme::ACCENT) == "#73c4e8");
    const QByteArray followSettings = settingsBytes();
    const auto waitFor = [&](auto ready, int timeout = 3000) {
        QElapsedTimer timer;
        timer.start();
        do {
            app.processEvents();
            if (ready()) return true;
            QThread::msleep(10);
        } while (timer.elapsed() < timeout);
        return false;
    };
    CHECK(write(globals, "[General]\nColorScheme=TestDark\nAccentColor=190,210,145\n"));
    CHECK(waitFor([] { return QByteArray(theme::ACCENT) == "#bed291"; }));
    const quint64 darkRevision = theme::revision();
    CHECK(write(globals,
        "[General]\nColorScheme=TestDark\nAccentColor=61,174,233\n"
        "[Colors:Window]\nBackgroundNormal=245,246,247\nForegroundNormal=28,29,30\n"
        "[Colors:View]\nBackgroundNormal=255,255,255\n"
        "[Colors:Selection]\nBackgroundNormal=100,120,140\n"));
    CHECK(waitFor([] { return QByteArray(theme::BG0) == "#f5f6f7"; }));
    CHECK(theme::revision() == darkRevision + 1 && settingsBytes() == followSettings);
    CHECK(app.palette().window().color() == QColor("#f5f6f7"));
    CHECK(theme::contrastRatio(QColor(theme::ACCENT), QColor(theme::BG0)) >= 4.5);
    CHECK(draft.text() == QStringLiteral("draft"));
    CHECK(theme::applyLivePreference(app, QStringLiteral("graphite")));
    const quint64 fixedRevision = theme::revision();
    CHECK(write(globals, "[General]\nColorScheme=TestDark\n"));
    CHECK(!waitFor([&] { return theme::revision() != fixedRevision; }, 400));
    CHECK(QByteArray(theme::BG0) == original.at(0).toLatin1());
    return 0;
}
