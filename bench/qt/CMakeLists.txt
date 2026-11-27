# Optional: the same scenarios as one compiled app. qmlcachegen compiles
# the QML ahead of time, so start time is closer to a shipped Qt app.
# Build: cmake -S . -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build -j6
# Run:   build/bench-qt hello -- script 600 0
cmake_minimum_required(VERSION 3.21)
project(bench_qt LANGUAGES CXX)

find_package(Qt6 6.5 REQUIRED COMPONENTS Quick QuickControls2)
qt_standard_project_setup(REQUIRES 6.5)

qt_add_executable(bench-qt main.cpp)

qt_add_qml_module(bench-qt
    URI Bench
    VERSION 1.0
    QML_FILES
        Bench.qml
        hello.qml
        list.qml
        form.qml
        dashboard.qml
        editor.qml
        cards.qml
        app.qml
)

target_link_libraries(bench-qt PRIVATE Qt6::Quick Qt6::QuickControls2)
