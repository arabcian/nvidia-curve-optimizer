#!/usr/bin/env python3
"""Exercise registry transitions and claims without Qt."""
from pathlib import Path
import os, subprocess, tempfile
root=Path(__file__).resolve().parents[1]
code=r'''
#include "operationregistry.h"
#include <cassert>
int main() {
    using namespace operations;
    Registry r;
    const auto a=r.begin("tune-helper"), b=r.begin("health-reader");
    assert(a!=b && r.active().size()==2);
    assert(r.transition(a,Phase::TimedOut));
    assert(!r.transition(a,Phase::OwnerGone));
    assert(r.active().at(a).phase==Phase::TimedOut && r.active().size()==2); // still running, still tracked
    assert(r.finish(b) && r.active().size()==1);
    assert(r.finish(a) && r.active().empty());
    assert(!r.finish(a) && !r.transition(a,Phase::OwnerGone));
    const auto c=r.begin("restore");
    assert(r.transition(c,Phase::OwnerGone) && r.active().size()==1);
    assert(r.finish(c) && r.active().empty());
    // A curve write refuses a second one until its process has exited, a timeout included; a reset may overtake it.
    const auto claims=[](const char *op) { return classify("nvcurve-root-helper",op); };
    const auto w=r.tryBegin("nvcurve-root-helper",claims("apply_gpu_offsets"));
    assert(w && r.transition(*w,Phase::TimedOut));
    assert(!r.tryBegin("nvcurve-root-helper",claims("apply_gpu_offsets")) && !r.tryBegin("nvcurve-root-helper",claims("read_gpu_curve")));
    assert(r.active().size()==1);
    const auto reset=r.tryBegin("nvcurve-root-helper",claims("reset_gpu_curve"));
    assert(reset && r.finish(*reset) && r.finish(*w));
    assert(r.tryBegin("nvcurve-root-helper",claims("apply_gpu_offsets")));
}
'''
with tempfile.TemporaryDirectory() as d:
    p=Path(d)/'test.cpp'; p.write_text(code)
    flags=os.environ.get('NVCURVE_TEST_CXXFLAGS','-O2').split()
    subprocess.run([os.environ.get('CXX','g++'),'-std=c++20','-Wall','-Wextra','-Werror',*flags,'-I',str(root/'src'),str(p),'-o',str(Path(d)/'test')],check=True)
    subprocess.run([str(Path(d)/'test')],check=True)
print('PASS helper lifetime')
