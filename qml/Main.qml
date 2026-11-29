import QtQuick
import Opela.Style
import Opela.Terminal
import Opela.Ui

AppWindow {
    title: terminal.title || "Terminal"
    quitShortcut: "Ctrl+Shift+Q"   // Ctrl+Q appartient au programme dans le terminal

    TerminalView {
        id: terminal
        anchors { fill: parent; margins: 6 }
        focus: true
        backgroundColor: Theme.background
        foregroundColor: Theme.text
        selectionColor: "#3c508c"
        onFinished: Qt.quit()
    }
}
