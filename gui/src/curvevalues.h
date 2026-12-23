#pragma once
// How a curve journal state is named in the UI. Read-only presentation.
#include <QString>

namespace curvevalues {

/// "'Daily' #1f2e3d4c": the state with its fingerprint, so equal names with other values read apart.
inline QString label(const QString &prettyState, const QString &fp) {
    return fp.isEmpty() ? prettyState : QStringLiteral("%1 #%2").arg(prettyState, fp);
}

}  // namespace curvevalues
