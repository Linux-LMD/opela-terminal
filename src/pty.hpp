#pragma once

#include <sys/types.h>

#include <QByteArray>
#include <QObject>
#include <QSocketNotifier>
#include <memory>

namespace opela::terminal {

// Un shell relié à un pseudo-terminal, lu et écrit sans bloquer l'interface.
class Pty : public QObject {
  Q_OBJECT

 public:
  using QObject::QObject;
  ~Pty() override;

  [[nodiscard]] bool start(int rows, int columns);  // lance $SHELL
  [[nodiscard]] bool running() const noexcept { return fd_ >= 0; }
  void write(const QByteArray& data);
  void resize(int rows, int columns);

 signals:
  void received(const QByteArray& data);
  void finished();  // le shell s'est terminé

 private:
  void read_available();
  void flush();
  void close_terminal();

  int fd_{-1};
  pid_t pid_{-1};
  QByteArray pending_;
  std::unique_ptr<QSocketNotifier> reader_;
  std::unique_ptr<QSocketNotifier> writer_;
};

}  // namespace opela::terminal
