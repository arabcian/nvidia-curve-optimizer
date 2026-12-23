#pragma once
// The table view and the CSV export of a chart's data.
#include <QList>
#include <QStringList>
#include <QWidget>

// Shared frozen presentation data; export fields from numericFrom onward must
// be numeric or empty, preceding text fields are spreadsheet-safe escaped.
namespace chartdata {
void table(QWidget *parent,const QStringList &headers,const QList<QStringList> &rows);
void exportRows(QWidget *parent,const QString &header,const QList<QStringList> &rows,int numericFrom);
}
