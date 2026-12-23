#pragma once
// Layout pieces shared by the pages. Presentation only: no hardware access and no polling.
#include "glyphs.h"
#include "theme.h"

#include <QBoxLayout>
#include <QEvent>
#include <QGridLayout>
#include <QSizePolicy>
#include <QString>
#include <QToolButton>
#include <QWidget>
#include <algorithm>

namespace experimentalui {

/// One compact disclosure for an advanced / rarely used section: the caller adds its panel right after it.
inline QToolButton *disclosure(const QString &text, QWidget *panel, bool expanded = false) {
    auto *toggle = new QToolButton;
    toggle->setObjectName(QStringLiteral("expDisclosure"));
    toggle->setText(text);
    toggle->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    // Full row: its top rule then spans the page like every other divider.
    toggle->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
    toggle->setArrowType(expanded ? Qt::DownArrow : Qt::RightArrow);
    toggle->setCheckable(true);
    toggle->setChecked(expanded);
    panel->setVisible(expanded);
    QObject::connect(toggle, &QToolButton::toggled, panel, [panel, toggle](bool on) {
        panel->setVisible(on);
        toggle->setArrowType(on ? Qt::DownArrow : Qt::RightArrow);
    });
    return toggle;
}

/// Parts side by side where the width has room for all of them, else one under the other.
class ColumnBox final : public QWidget {
public:
    explicit ColumnBox(int spacing = theme::GAP_XL) : row_(new QBoxLayout(QBoxLayout::LeftToRight, this)) {
        row_->setContentsMargins(0, 0, 0, 0);
        row_->setSpacing(spacing);
        // The layout's own minimum would keep the box as wide as all columns together.
        row_->setSizeConstraint(QLayout::SetNoConstraint);
        setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Preferred);
    }
    void addPart(QWidget *part, int stretch = 1) {
        row_->addWidget(part, stretch);
        parts_.append(part);
    }
    // A titled column of caption | control rows.
    QGridLayout *addColumn(const QString &title, const char *glyph) {
        auto *grid = new QGridLayout;
        grid->setHorizontalSpacing(theme::GAP_S);
        grid->setVerticalSpacing(6);
        grid->setColumnStretch(1, 1);
        auto *host = new QWidget;
        auto *column = new QVBoxLayout(host);
        column->setContentsMargins(0, 0, 0, 0);
        column->setSpacing(theme::GAP_S);
        auto *head = new glyphs::Caption(title, QString::fromLatin1(glyph), 14);
        head->setProperty("role", "groupTitle");
        column->addWidget(head);
        column->addLayout(grid);
        column->addStretch(1);
        addPart(host);
        return grid;
    }
    void fit(int width) {
        int all = -row_->spacing();
        for (const QWidget *part : std::as_const(parts_))
            if (!part->isHidden()) all += part->minimumSizeHint().width() + row_->spacing();
        const auto want = !stacked_ && width >= all ? QBoxLayout::LeftToRight : QBoxLayout::TopToBottom;
        if (row_->direction() != want) { row_->setDirection(want); updateGeometry(); }
    }
    // One under the other whatever the width (a neighbour has the other half of the page).
    void setStacked(bool on) {
        stacked_ = on;
        fit(isVisible() ? width() : on ? 0 : QWIDGETSIZE_MAX);
    }
    QSize minimumSizeHint() const override {
        int width = 0, height = 0;
        const bool across = row_->direction() == QBoxLayout::LeftToRight;
        for (const QWidget *part : parts_) {
            if (part->isHidden()) continue;
            const QSize need = part->minimumSizeHint();
            width = std::max(width, need.width());
            height = across ? std::max(height, need.height()) : height + need.height() + (height ? row_->spacing() : 0);
        }
        return {width, height};
    }
    QSize sizeHint() const override { return minimumSizeHint(); }

protected:
    bool event(QEvent *e) override {
        // A page not shown yet has no real width to decide on.
        if (isVisible() && (e->type() == QEvent::Show || e->type() == QEvent::Resize || e->type() == QEvent::LayoutRequest))
            fit(width());
        return QWidget::event(e);
    }

private:
    QBoxLayout *row_;
    bool stacked_ = false;
    QList<QWidget *> parts_;
};

}  // namespace experimentalui
