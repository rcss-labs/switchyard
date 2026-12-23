cmake_minimum_required(VERSION 3.24)

# The app and Core are released together, so the app takes its version from [workspace.package] in the root
# Cargo.toml: a release cannot ship an app that still reports an older version. The literal below is used only when
# that file is not reachable (a build from a copy of apps/kde alone), and then the build says so.
set(SY_FALLBACK_VERSION 0.1.0)
set(SY_CARGO_TOML "${CMAKE_CURRENT_SOURCE_DIR}/../../Cargo.toml")
if(EXISTS "${SY_CARGO_TOML}")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${SY_CARGO_TOML}")
    file(READ "${SY_CARGO_TOML}" SY_CARGO_TEXT)
    # From the [workspace.package] header to the next table header: the first `version = "..."` line.
    if(NOT SY_CARGO_TEXT MATCHES "\\[workspace\\.package\\][^[]*version[ \t]*=[ \t]*\"([0-9][^\"]*)\"")
        message(FATAL_ERROR "Cannot find the version in [workspace.package] of ${SY_CARGO_TOML}")
    endif()
    set(SY_APP_VERSION "${CMAKE_MATCH_1}")
else()
    message(WARNING "${SY_CARGO_TOML} is not reachable: using version ${SY_FALLBACK_VERSION}, which may not match the release")
    set(SY_APP_VERSION ${SY_FALLBACK_VERSION})
endif()
project(switchyard-kde VERSION ${SY_APP_VERSION} LANGUAGES CXX)

set(QT_MIN_VERSION 6.6)
# 6.6: KColorSchemeManager::instance(), used for the Theme setting.
set(KF_MIN_VERSION 6.6)
find_package(ECM ${KF_MIN_VERSION} REQUIRED NO_MODULE)
set(CMAKE_MODULE_PATH ${ECM_MODULE_PATH})

include(KDEInstallDirs)
include(KDECMakeSettings)
include(ECMQmlModule)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 ${QT_MIN_VERSION} REQUIRED COMPONENTS Core Network Gui Widgets Qml Quick QuickWidgets QuickControls2 DBus)
if(BUILD_TESTING)
    find_package(Qt6 ${QT_MIN_VERSION} REQUIRED COMPONENTS Test QuickTest)
endif()
find_package(KF6 ${KF_MIN_VERSION} REQUIRED COMPONENTS CoreAddons I18n Notifications StatusNotifierItem Parts Kirigami ColorScheme)

add_subdirectory(src)
if(BUILD_TESTING)
    add_subdirectory(tests)
endif()
