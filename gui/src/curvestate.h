#pragma once
// Which curve is in effect right now: a GPU's last line of this boot in the root helper's curve journal
// (/var/lib/nvcurve/oc-journal.jsonl). A reboot puts the stock curve back, so only the current boot's lines
// count. "stock", "profile:NAME" or "custom".
#include <QJsonObject>
#include <QString>

namespace curvestate {
/// Kernel boot id: ties a recorded write to the boot it ran in.
QString bootId();
/// The state of GPU `gpu` (NvAPI index) with what was written: {"state", "fp"? (short fingerprint, not for
/// stock), "values"?}.
QJsonObject record(int gpu);
}
