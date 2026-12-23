// curvevalues: a state with its fingerprint.
#include "../src/curvevalues.h"
#include <cstdio>
#include <cstdlib>
#define CHECK(x) do { if (!(x)) { std::fprintf(stderr, "FAILED %s line %d\n", #x, __LINE__); return EXIT_FAILURE; } } while (0)
int main() {
    CHECK(curvevalues::label(QStringLiteral("'Daily'"), QStringLiteral("0a1b2c3d")) == QStringLiteral("'Daily' #0a1b2c3d"));
    CHECK(curvevalues::label(QStringLiteral("stock"), QString()) == QStringLiteral("stock"));
    return EXIT_SUCCESS;
}
