#include "opela/ui/application.hpp"

int main(int argc, char* argv[]) {
  return opela::ui::run_application(argc, argv,
                                    {.id = QStringLiteral("opela-terminal"),
                                     .display_name = QStringLiteral("Terminal"),
                                     .qml_module = QStringLiteral("Opela.Terminal")});
}
