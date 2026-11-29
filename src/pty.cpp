#include "pty.hpp"

#include <fcntl.h>
#include <pty.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <unistd.h>

#include <QFileInfo>
#include <QProcessEnvironment>
#include <array>
#include <cerrno>
#include <csignal>
#include <vector>

namespace opela::terminal {

namespace {
winsize window_size(int rows, int columns) {
  winsize size{};
  size.ws_row = static_cast<unsigned short>(rows);
  size.ws_col = static_cast<unsigned short>(columns);
  return size;
}

QByteArray shell_path() {
  const QString preferred = qEnvironmentVariable("SHELL");
  for (const QString& candidate : {preferred, QStringLiteral("/bin/bash")}) {
    if (!candidate.isEmpty() && QFileInfo{candidate}.isExecutable()) return candidate.toLocal8Bit();
  }
  return QByteArrayLiteral("/bin/sh");
}
}  // namespace

Pty::~Pty() { close_terminal(); }

bool Pty::start(int rows, int columns) {
  // Tout est préparé avant fork : l'enfant d'un processus multi-fils ne doit rien allouer.
  QByteArray shell = shell_path();
  QProcessEnvironment environment = QProcessEnvironment::systemEnvironment();
  environment.insert(QStringLiteral("TERM"), QStringLiteral("xterm-256color"));
  environment.insert(QStringLiteral("COLORTERM"), QStringLiteral("truecolor"));
  environment.remove(QStringLiteral("COLUMNS"));
  environment.remove(QStringLiteral("LINES"));
  QList<QByteArray> entries;
  for (const QString& entry : environment.toStringList()) entries << entry.toLocal8Bit();
  std::vector<char*> envp;
  for (QByteArray& entry : entries) envp.push_back(entry.data());
  envp.push_back(nullptr);
  std::array<char*, 2> argv{shell.data(), nullptr};

  winsize size = window_size(rows, columns);
  pid_ = forkpty(&fd_, nullptr, nullptr, &size);
  if (pid_ < 0) {
    qWarning("opela-terminal : forkpty a échoué");
    fd_ = -1;
    return false;
  }
  if (pid_ == 0) {
    // Signaux à leur état normal, sinon Ctrl+C resterait sans effet dans le shell.
    sigset_t none;
    sigemptyset(&none);
    sigprocmask(SIG_SETMASK, &none, nullptr);
    for (const int signal_number : {SIGHUP, SIGINT, SIGQUIT, SIGPIPE, SIGTERM}) {
      signal(signal_number, SIG_DFL);
    }
    execve(argv[0], argv.data(), envp.data());
    _exit(127);
  }

  fcntl(fd_, F_SETFD, FD_CLOEXEC);
  fcntl(fd_, F_SETFL, fcntl(fd_, F_GETFL) | O_NONBLOCK);
  reader_ = std::make_unique<QSocketNotifier>(fd_, QSocketNotifier::Read);
  connect(reader_.get(), &QSocketNotifier::activated, this, &Pty::read_available);
  writer_ = std::make_unique<QSocketNotifier>(fd_, QSocketNotifier::Write);
  writer_->setEnabled(false);
  connect(writer_.get(), &QSocketNotifier::activated, this, &Pty::flush);
  return true;
}

void Pty::write(const QByteArray& data) {
  if (fd_ < 0) return;
  pending_ += data;
  flush();
}

void Pty::resize(int rows, int columns) {
  if (fd_ < 0) return;
  winsize size = window_size(rows, columns);
  ioctl(fd_, TIOCSWINSZ, &size);
}

void Pty::read_available() {
  // Quantité bornée par réveil : une sortie sans fin ne doit pas figer l'interface.
  std::array<char, 65536> buffer{};
  const ssize_t length = ::read(fd_, buffer.data(), buffer.size());
  if (length > 0) {
    emit received(QByteArray{buffer.data(), static_cast<qsizetype>(length)});
  } else if (length == 0 || (errno != EAGAIN && errno != EINTR)) {
    close_terminal();
    emit finished();
  }
}

void Pty::flush() {
  while (!pending_.isEmpty()) {
    const ssize_t written =
        ::write(fd_, pending_.constData(), static_cast<std::size_t>(pending_.size()));
    if (written < 0) {
      if (errno == EINTR) continue;
      if (errno != EAGAIN) pending_.clear();
      break;
    }
    pending_.remove(0, static_cast<qsizetype>(written));
  }
  writer_->setEnabled(!pending_.isEmpty());
}

void Pty::close_terminal() {
  // Les notifieurs peuvent être en train d'émettre : désactivation puis destruction différée.
  for (auto* notifier : {&reader_, &writer_}) {
    if (*notifier) {
      (*notifier)->setEnabled(false);
      notifier->release()->deleteLater();
    }
  }
  if (fd_ >= 0) {
    ::close(fd_);  // envoie SIGHUP au shell
    fd_ = -1;
  }
  if (pid_ > 0 && waitpid(pid_, nullptr, WNOHANG) == pid_) pid_ = -1;
}

}  // namespace opela::terminal
