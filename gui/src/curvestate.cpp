#include "curvestate.h"

#include <QFile>
#include <QJsonDocument>

namespace curvestate {

static const char *JOURNAL = "/var/lib/nvcurve/oc-journal.jsonl";

QString bootId() {
    QFile f(QStringLiteral("/proc/sys/kernel/random/boot_id"));
    return f.open(QIODevice::ReadOnly) ? QString::fromLatin1(f.read(64)).trimmed() : QString();
}

QJsonObject record(int gpu) {
    QJsonObject last{{"state", QStringLiteral("stock")}};
    QFile f(QString::fromLatin1(JOURNAL));
    if (!f.open(QIODevice::ReadOnly) || f.size() > (1 << 20)) return last;
    const QString boot = bootId();
    qint64 newest = -1;
    for (const QByteArray &line : f.readAll().split('\n')) {
        const QJsonObject o = QJsonDocument::fromJson(line).object();
        const qint64 t = o.value("t").toInteger();
        if (o.isEmpty() || o.value("boot").toString() != boot || o.value("gpu").toInt(-1) != gpu || t < newest) continue;
        newest = t;
        QString state = o.value("state").toString();
        if (state == QLatin1String("reset")) state = QStringLiteral("stock");
        last = {{"state", state}};
        if (const QString fp = o.value("fp").toString(); fp.size() == 8 && state != QLatin1String("stock")) last["fp"] = fp;
        if (const QJsonValue v = o.value("values"); v.isObject()) last["values"] = v;
    }
    return last;
}

}  // namespace curvestate
