find_package(PkgConfig REQUIRED)
pkg_check_modules(VTERM IMPORTED_TARGET vterm)
if(NOT VTERM_FOUND)
  message(WARNING "libvterm introuvable : opela-terminal n'est pas construit "
                  "(paquet « libvterm-dev » sur Debian, « libvterm » sur Arch).")
  return()
endif()

opela_add_app(terminal
  URI Opela.Terminal
  QML_FILES
    qml/Main.qml
  SOURCES
    src/pty.cpp
    src/pty.hpp
    src/terminal_view.cpp
    src/terminal_view.hpp
  DEPENDENCIES
    QtQuick
  LIBRARIES
    Qt6::Gui PkgConfig::VTERM util)
