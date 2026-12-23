// experimentalui::ColumnBox: parts side by side where the width has room, else one under the other.
#include "../src/experimentalui.h"
#include <QApplication>
#include <QVBoxLayout>
#include <cstdio>
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "Failed: %s (line %d)\n", #x, __LINE__); return 1; } } while (false)

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    QWidget window;
    auto *outer = new QVBoxLayout(&window);
    auto *box = new experimentalui::ColumnBox;
    outer->addWidget(box);
    QWidget *parts[3];
    for (auto *&part : parts) {
        part = new QWidget;
        (new QVBoxLayout(part))->addWidget(new QWidget);
        part->layout()->itemAt(0)->widget()->setMinimumSize(200, 50);
        box->addPart(part);
    }
    const auto across = [&](int width) {
        window.resize(width, 400);
        for (int i = 0; i < 5; ++i) app.processEvents();
        return parts[0]->y() == parts[1]->y() && parts[1]->x() > parts[0]->x();
    };
    window.resize(900, 400);
    window.show();
    CHECK(across(900));
    CHECK(!across(400) && parts[1]->y() > parts[0]->y() && parts[1]->x() == parts[0]->x());
    parts[2]->hide();  // room for the two that are left
    CHECK(across(500));
    box->setStacked(true);
    CHECK(!across(900));
    box->setStacked(false);
    CHECK(across(900));
}
