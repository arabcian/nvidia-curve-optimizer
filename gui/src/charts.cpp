#include "charts.h"
#include <QAbstractTableModel>
#include <QDialog>
#include <QDialogButtonBox>
#include <QProgressBar>
#include <QTableView>
#include <QTimer>
#include <QHeaderView>
#include <QVBoxLayout>

#include <QCoreApplication>
#include <QFileDialog>
#include <QMessageBox>
#include <QSaveFile>
#include <QTextStream>
#include <QStringList>
#include <algorithm>
#include <functional>

namespace {
class ChartTableModel final : public QAbstractTableModel {
public:
    ChartTableModel(const QStringList &headers, const QList<QStringList> &rows, QObject *parent)
        : QAbstractTableModel(parent), headers_(headers), rows_(rows), columns_(int(headers.size())) {
        for (const auto &row : std::as_const(rows_)) columns_ = std::max(columns_, int(row.size()));
    }
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(rows_.size()); }
    int columnCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : columns_; }
    QVariant data(const QModelIndex &index, int role) const override {
        if (role != Qt::DisplayRole || !checkIndex(index, CheckIndexOption::IndexIsValid)) return {};
        return rows_.at(index.row()).value(index.column());
    }
    QVariant headerData(int section, Qt::Orientation orientation, int role) const override {
        if (orientation == Qt::Horizontal && role == Qt::DisplayRole && section >= 0 && section < headers_.size())
            return headers_.at(section);
        return QAbstractTableModel::headerData(section, orientation, role);
    }
private:
    QStringList headers_;
    QList<QStringList> rows_;
    int columns_;
};

// Text fields from a log are never emitted as executable spreadsheet formulas.
QString csvText(QString value) {
    value.prepend(QLatin1Char('\''));
    value.replace(QLatin1Char('"'),QStringLiteral("\"\""));
    return QLatin1Char('"')+value+QLatin1Char('"');
}

void writeCsv(QWidget *parent, const QString &title, const QString &header, qsizetype count,
              const std::function<void(QTextStream &, qsizetype)> &writeRow) {
    const QString path = QFileDialog::getSaveFileName(parent, title, {}, QCoreApplication::translate("ChartData", "CSV (*.csv)"));
    if (path.isEmpty()) return;
    QSaveFile file(path);
    const auto reportError = [&] {
        QMessageBox::warning(parent, QCoreApplication::translate("ChartData", "Export failed"), file.errorString());
    };
    if (!file.open(QIODevice::WriteOnly)) { reportError(); return; }
    QTextStream out(&file);
    out.setRealNumberPrecision(17);
    out << header << '\n';
    qsizetype index = 0;
    constexpr qsizetype batchSize = 4096;
    const auto writeBatch = [&] {
        const auto stop = index + std::min(batchSize, count - index);
        for (; index < stop && out.status() == QTextStream::Ok; ++index) writeRow(out, index);
    };
    if (count <= batchSize) {
        writeBatch();
    } else {
        QDialog progress(parent);
        progress.setObjectName(QStringLiteral("chartExportProgress"));
        progress.setWindowTitle(title);
        progress.setMinimumWidth(320);
        auto *layout = new QVBoxLayout(&progress);
        auto *bar = new QProgressBar;
        bar->setRange(0, 1000);
        bar->setValue(0);
        layout->addWidget(bar);
        auto *buttons = new QDialogButtonBox(QDialogButtonBox::Cancel);
        layout->addWidget(buttons);
        QObject::connect(buttons, &QDialogButtonBox::rejected, &progress, &QDialog::reject);
        QTimer timer;
        QObject::connect(&timer, &QTimer::timeout, &progress, [&] {
            writeBatch();
            bar->setValue(int(1000.0 * double(index) / double(count)));
            if (index == count || out.status() != QTextStream::Ok) {
                timer.stop();
                progress.accept();
            }
        });
        timer.start(0);
        if (progress.exec() != QDialog::Accepted) return;
    }
    out.flush();
    if (out.status() != QTextStream::Ok || !file.commit()) reportError();
}

void writeTextFields(QTextStream &out, const QStringList &row, int numericFrom) {
    for (qsizetype i = 0; i < row.size(); ++i) {
        if (i) out << ',';
        out << (i < numericFrom ? csvText(row.at(i)) : row.at(i));
    }
    out << '\n';
}
} // namespace

namespace chartdata {
void table(QWidget *parent,const QStringList &headers,const QList<QStringList> &rows) {
    QDialog d(parent); d.setObjectName(QStringLiteral("chartData"));d.setWindowTitle(QCoreApplication::translate("ChartData","Chart data"));d.resize(720,480);
    auto *layout=new QVBoxLayout(&d);auto *view=new QTableView;
    view->setModel(new ChartTableModel(headers, rows, view));
    view->setEditTriggers(QAbstractItemView::NoEditTriggers);view->horizontalHeader()->setStretchLastSection(true);layout->addWidget(view);
    auto *buttons=new QDialogButtonBox(QDialogButtonBox::Close);QObject::connect(buttons,&QDialogButtonBox::rejected,&d,&QDialog::reject);layout->addWidget(buttons);d.exec();
}
void exportRows(QWidget *parent,const QString &header,const QList<QStringList> &rows,int numericFrom) {
    writeCsv(parent, QCoreApplication::translate("ChartData", "Export chart data"), header, rows.size(),
             [&](QTextStream &out, qsizetype i) { writeTextFields(out, rows.at(i), numericFrom); });
}

} // namespace chartdata
