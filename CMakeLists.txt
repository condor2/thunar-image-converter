# SPDX-License-Identifier: GPL-3.0-or-later
cmake_minimum_required(VERSION 3.20)

project(thunar-image-converter
    VERSION 0.4.6
    DESCRIPTION "Batch image resize, rotate and conversion integration for Xfce Thunar"
    LANGUAGES CXX
)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.5 REQUIRED COMPONENTS Widgets LinguistTools)

add_executable(thunar-image-converter
    src/main.cpp
    src/imageconverterdialog.cpp
    src/imageconverterdialog.h
    src/imagemagickrunner.cpp
    src/imagemagickrunner.h
    src/jpegorientation.cpp
    src/jpegorientation.h
)

target_link_libraries(thunar-image-converter PRIVATE Qt6::Widgets)

target_compile_definitions(thunar-image-converter PRIVATE
    APP_VERSION="${PROJECT_VERSION}"
)

# Qt 6.7+ defers source-target collection in qt_add_translations().  Explicit
# source targets avoid the deferred-target mis-detection seen with newer Qt/CMake.
if(Qt6_VERSION VERSION_GREATER_EQUAL "6.7.0")
    qt_add_translations(
        TARGETS thunar-image-converter
        SOURCE_TARGETS thunar-image-converter
        TS_FILES translations/thunar-image-converter_ro.ts
        RESOURCE_PREFIX "/i18n"
        IMMEDIATE_CALL
    )
else()
    qt_add_translations(thunar-image-converter
        TS_FILES translations/thunar-image-converter_ro.ts
        RESOURCE_PREFIX "/i18n"
    )
endif()

include(GNUInstallDirs)
install(TARGETS thunar-image-converter
    RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR}
)
