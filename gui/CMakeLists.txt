cmake_minimum_required(VERSION 3.19)
project(nvcurve-gui VERSION 1.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets Svg)
# Optional: compiles the translations into the executable. Without it the interface is English only.
find_package(Qt6 6.4 OPTIONAL_COMPONENTS LinguistTools)

# Where the root helpers live. Must match the polkit exec.path annotations.
set(NVCURVE_HELPER_DIR "/usr/local/libexec/nvcurve-gui" CACHE PATH "Installed root helper directory")

add_executable(nvcurve-gui
    src/main.cpp
    src/icon.cpp         src/icon.h
    src/theme.cpp        src/theme.h
    src/privileged.cpp   src/privileged.h
    src/vfcurvewidget.cpp src/vfcurvewidget.h
    src/nvidiatab.cpp    src/nvidiatab.h
    src/trialbar.cpp     src/trialbar.h
    src/nvregdialog.cpp  src/nvregdialog.h
    src/userhelper.cpp   src/userhelper.h
    src/charts.cpp       src/charts.h
    src/gpustress.cpp    src/gpustress.h
    src/gpustressbox.cpp src/gpustressbox.h
    src/curvestate.cpp   src/curvestate.h
    src/unlock.cpp       src/unlock.h
    src/i18n.cpp         src/i18n.h
    src/operationevents.h
)
# Theme glyphs (checkbox tick, spin/combo chevrons), @2x for HiDPI. Compiled
# with qt_add_resources, not AUTORCC: CMake's Makefile generator runs the
# AUTORCC step through /bin/sh without escaping '(' — a checkout under a path
# like "files (1)" failed with a shell syntax error.
qt_add_resources(nvcurve-gui theme
    PREFIX /theme
    BASE data/theme
    FILES
        data/theme/check.png data/theme/check@2x.png
        data/theme/check-light.png data/theme/check-light@2x.png
        data/theme/chev-down.png data/theme/chev-down@2x.png
        data/theme/chev-up.png data/theme/chev-up@2x.png
        data/theme/chev-down-off.png data/theme/chev-down-off@2x.png
        data/theme/chev-up-off.png data/theme/chev-up-off@2x.png)
# App icon (window, header mark): the same SVG that is installed to hicolor.
qt_add_resources(nvcurve-gui appicon
    PREFIX /
    BASE data
    FILES data/nvcurve-gui.svg)

# Translations: i18n/nvcurve-gui_<lang>.ts -> :/i18n/*.qm. Keep src/i18n.cpp (AVAILABLE) in step.
if(Qt6LinguistTools_FOUND)
    qt_add_translations(nvcurve-gui TS_FILES i18n/nvcurve-gui_tr.ts RESOURCE_PREFIX /i18n)
else()
    message(STATUS "Qt6 LinguistTools not found: building without translations (English only)")
endif()

target_compile_definitions(nvcurve-gui PRIVATE
    NVCURVE_VERSION="${PROJECT_VERSION}"
    NVCURVE_HELPER_DIR="${NVCURVE_HELPER_DIR}"
    QT_NO_KEYWORDS)
target_compile_options(nvcurve-gui PRIVATE -Wall -Wextra -Wpedantic)

# ── Optimization / hardening (driven by install.sh; all optional) ────────────
option(NVCURVE_LTO "Link-time optimization" ON)
option(NVCURVE_HARDEN "Stack protector, FORTIFY_SOURCE=3, CET, full RELRO, PIE" ON)

if(NVCURVE_LTO)
    include(CheckIPOSupported)
    check_ipo_supported(RESULT _ipo OUTPUT _ipo_msg LANGUAGES CXX)
    if(_ipo)
        set_property(TARGET nvcurve-gui PROPERTY INTERPROCEDURAL_OPTIMIZATION ON)
    else()
        message(WARNING "LTO not supported by this toolchain: ${_ipo_msg}")
    endif()
endif()
# Smaller binary / fewer relocations: drop unreferenced sections, link only
# libraries actually used, no PLT indirection for Qt calls.
if(NOT CMAKE_BUILD_TYPE STREQUAL "Debug")
    # -O3 explicitly: the value must not depend on CMAKE_CXX_FLAGS_RELEASE, which distro
    # toolchain files and CXXFLAGS in the environment are free to change.
    target_compile_options(nvcurve-gui PRIVATE -O3 -ffunction-sections -fdata-sections -fno-plt)
    target_link_options(nvcurve-gui PRIVATE -Wl,--gc-sections -Wl,--as-needed -Wl,-O1)
endif()
if(NVCURVE_HARDEN)
    # PIE via -pie on the link only. POSITION_INDEPENDENT_CODE put -fPIE on the link line, and with
    # LTO the final codegen followed it: copy relocations of Qt data (staticMetaObject, ...), which
    # Qt6 does not support -- the GUI crashed in the QApplication constructor. The objects are
    # already -fPIC (Qt6::Core adds it), which a PIE executable accepts.
    target_link_options(nvcurve-gui PRIVATE -pie)
    target_compile_options(nvcurve-gui PRIVATE
        -fstack-protector-strong -fstack-clash-protection
        $<$<NOT:$<CONFIG:Debug>>:-U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=3>)
    include(CheckCXXCompilerFlag)
    # libstdc++ bounds checks (vector/string/array operator[], front/back on empty containers):
    # an out-of-range index aborts instead of corrupting memory. Ignored by other C++ libraries.
    target_compile_definitions(nvcurve-gui PRIVATE _GLIBCXX_ASSERTIONS)
    # Zero-initialise automatic variables (GCC 12+, clang 16+); skipped where unsupported.
    check_cxx_compiler_flag(-ftrivial-auto-var-init=zero _autoinit)
    if(_autoinit)
        target_compile_options(nvcurve-gui PRIVATE -ftrivial-auto-var-init=zero)
    endif()
    check_cxx_compiler_flag(-fcf-protection=full _cet)
    if(_cet)
        target_compile_options(nvcurve-gui PRIVATE -fcf-protection=full)
    endif()
    target_link_options(nvcurve-gui PRIVATE -Wl,-z,relro,-z,now -Wl,-z,noexecstack)
endif()
target_link_libraries(nvcurve-gui PRIVATE Qt6::Widgets Qt6::Svg ${CMAKE_DL_LIBS})

include(GNUInstallDirs)
install(TARGETS nvcurve-gui RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(FILES data/nvcurve-gui.svg DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps)

option(NVCURVE_BUILD_TESTS "Build the unit tests" OFF)
if(NVCURVE_BUILD_TESTS)
    enable_testing()
    foreach(spec IN ITEMS
            "gpustress|src/gpustress.cpp"
            "curvejournal|"
            "curvereadback|"
            "curvevalues|"
            "tunejournal|"
            "vflive|"
            "vfshape|"
            "i18n|src/i18n.cpp+src/i18n.h")
        string(REPLACE "|" ";" parts "${spec}")
        list(GET parts 0 test)
        list(GET parts 1 extra)
        string(REPLACE "+" ";" extra "${extra}")
        add_executable(nvcurve-${test}-test tests/${test}_test.cpp ${extra})
        target_link_libraries(nvcurve-${test}-test PRIVATE Qt6::Core)
        target_compile_definitions(nvcurve-${test}-test PRIVATE QT_NO_KEYWORDS)
        add_test(NAME ${test} COMMAND nvcurve-${test}-test)
    endforeach()
    # Qt Widgets tests, without a display.
    foreach(spec IN ITEMS
            "columnbox|src/theme.cpp+src/theme.h"
            "theme_runtime|src/theme.cpp+src/theme.h"
            "trialbar|src/trialbar.cpp+src/trialbar.h+src/operationevents.h+src/theme.cpp+src/theme.h"
            "unlock|src/unlock.cpp+src/unlock.h"
            "nvregdialog|src/nvregdialog.cpp+src/nvregdialog.h+src/unlock.cpp+src/unlock.h+src/userhelper.cpp+src/userhelper.h+src/theme.cpp+src/theme.h")
        string(REPLACE "|" ";" parts "${spec}")
        list(GET parts 0 test)
        list(GET parts 1 extra)
        string(REPLACE "+" ";" extra "${extra}")
        add_executable(nvcurve-${test}-test tests/${test}_test.cpp ${extra})
        target_link_libraries(nvcurve-${test}-test PRIVATE Qt6::Widgets)
        target_compile_definitions(nvcurve-${test}-test PRIVATE QT_NO_KEYWORDS NVCURVE_HELPER_DIR="/nonexistent-nvcurve-test")
        add_test(NAME ${test} COMMAND nvcurve-${test}-test)
        set_tests_properties(${test} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 60)
    endforeach()
    # The real NvidiaTab against fake driver libraries and stand-ins for privileged::.
    add_library(nvcurve-fake-nvml SHARED tests/fake_nvml.cpp)
    set_target_properties(nvcurve-fake-nvml PROPERTIES OUTPUT_NAME nvidia-ml SOVERSION 1
                          LIBRARY_OUTPUT_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/fake-nvml)
    add_library(nvcurve-fake-nvml-minimal SHARED tests/fake_nvml.cpp)
    target_compile_definitions(nvcurve-fake-nvml-minimal PRIVATE NVCURVE_FAKE_NVML_MINIMAL)
    set_target_properties(nvcurve-fake-nvml-minimal PROPERTIES OUTPUT_NAME nvidia-ml SOVERSION 1
                          LIBRARY_OUTPUT_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/fake-nvml-minimal)
    add_library(nvcurve-fake-cuda SHARED tests/fake_cuda.cpp)
    set_target_properties(nvcurve-fake-cuda PROPERTIES OUTPUT_NAME cuda SOVERSION 1
                          LIBRARY_OUTPUT_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/fake-cuda)
    add_executable(nvcurve-gpucurve-test tests/gpucurve_test.cpp
        src/nvidiatab.cpp src/nvidiatab.h src/vfcurvewidget.cpp src/vfcurvewidget.h src/curvestate.cpp
        src/unlock.cpp src/unlock.h src/theme.cpp src/theme.h src/charts.cpp src/charts.h
        src/trialbar.cpp src/trialbar.h src/nvregdialog.cpp src/nvregdialog.h
        src/userhelper.cpp src/userhelper.h src/operationevents.h)
    target_link_libraries(nvcurve-gpucurve-test PRIVATE Qt6::Widgets ${CMAKE_DL_LIBS})
    target_compile_definitions(nvcurve-gpucurve-test PRIVATE QT_NO_KEYWORDS
        NVCURVE_HELPER_DIR="/nonexistent-nvcurve-test" NVCURVE_VERSION="fixture")
    add_dependencies(nvcurve-gpucurve-test nvcurve-fake-nvml nvcurve-fake-nvml-minimal nvcurve-fake-cuda)
    add_test(NAME gpucurve COMMAND nvcurve-gpucurve-test)
    set_tests_properties(gpucurve PROPERTIES TIMEOUT 120 ENVIRONMENT
        "QT_QPA_PLATFORM=offscreen;LD_LIBRARY_PATH=${CMAKE_CURRENT_BINARY_DIR}/fake-nvml:${CMAKE_CURRENT_BINARY_DIR}/fake-cuda")
    add_test(NAME gpucurve-widget-150 COMMAND nvcurve-gpucurve-test --widget)
    set_tests_properties(gpucurve-widget-150 PROPERTIES TIMEOUT 60 ENVIRONMENT
        "QT_QPA_PLATFORM=offscreen;QT_SCALE_FACTOR=1.5")
    add_test(NAME gpucurve-minimal-nvml COMMAND nvcurve-gpucurve-test --minimal)
    set_tests_properties(gpucurve-minimal-nvml PROPERTIES TIMEOUT 30 ENVIRONMENT
        "QT_QPA_PLATFORM=offscreen;LD_LIBRARY_PATH=${CMAKE_CURRENT_BINARY_DIR}/fake-nvml-minimal")
    add_executable(nvcurve-privileged-lifecycle-test tests/privileged_lifecycle_test.cpp src/privileged.cpp src/operationevents.h)
    target_link_libraries(nvcurve-privileged-lifecycle-test PRIVATE Qt6::Core)
    target_compile_definitions(nvcurve-privileged-lifecycle-test PRIVATE QT_NO_KEYWORDS
        NVCURVE_HELPER_DIR="/nonexistent-nvcurve-test" NVCURVE_VERSION="fixture" NVCURVE_PRIVILEGED_FIXTURE)
    add_test(NAME privileged-lifecycle COMMAND nvcurve-privileged-lifecycle-test)
    set_tests_properties(privileged-lifecycle PROPERTIES TIMEOUT 40)
    # Qt-free tests that compile the operation registry and palette sources as they are.
    find_package(Python3 COMPONENTS Interpreter)
    if(Python3_FOUND)
        foreach(test IN ITEMS curveplan operationreceipt palettecontrast)
            add_test(NAME ${test} COMMAND Python3::Interpreter ${CMAKE_CURRENT_SOURCE_DIR}/tests/${test}_native_test.py)
        endforeach()
    endif()
endif()
