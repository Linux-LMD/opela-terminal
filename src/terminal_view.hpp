#pragma once

#include <vterm.h>

#include <QColor>
#include <QFont>
#include <QPoint>
#include <QQuickPaintedItem>
#include <QString>
#include <QtQml/qqmlregistration.h>
#include <array>
#include <deque>
#include <memory>
#include <optional>
#include <vector>

#include "pty.hpp"

namespace opela::terminal {

// Émulateur de terminal : libvterm interprète la sortie du shell, cet élément la dessine
// et transmet le clavier. Ctrl+Maj+C copie, Ctrl+Maj+V colle, Maj+Page défile.
class TerminalView : public QQuickPaintedItem {
  Q_OBJECT
  QML_ELEMENT
  Q_PROPERTY(QString title READ title NOTIFY titleChanged)
  Q_PROPERTY(QColor backgroundColor MEMBER background_ NOTIFY colorsChanged)
  Q_PROPERTY(QColor foregroundColor MEMBER foreground_ NOTIFY colorsChanged)
  Q_PROPERTY(QColor selectionColor MEMBER selection_color_ NOTIFY colorsChanged)

 public:
  explicit TerminalView(QQuickItem* parent = nullptr);

  [[nodiscard]] QString title() const { return title_; }
  void paint(QPainter* painter) override;

 signals:
  void titleChanged();
  void colorsChanged();
  void finished();

 protected:
  void geometryChange(const QRectF& new_geometry, const QRectF& old_geometry) override;
  void keyPressEvent(QKeyEvent* event) override;
  void inputMethodEvent(QInputMethodEvent* event) override;
  void mousePressEvent(QMouseEvent* event) override;
  void mouseMoveEvent(QMouseEvent* event) override;
  void wheelEvent(QWheelEvent* event) override;
  void focusInEvent(QFocusEvent* event) override;
  void focusOutEvent(QFocusEvent* event) override;

 private:
  struct VTermDeleter {
    void operator()(VTerm* vt) const noexcept { vterm_free(vt); }
  };
  // Position d'une cellule ; ligne négative : dans l'historique. (x : colonne, y : ligne)
  using Cell = QPoint;

  void update_grid();
  void create_terminal();
  void feed(const QByteArray& data);
  void type_text(const QString& text, VTermModifier modifiers);
  void scroll_by(int lines);
  void copy_selection() const;
  void paste();
  [[nodiscard]] VTermScreenCell cell_at(int line, int column) const;
  [[nodiscard]] Cell cell_under(const QPointF& position) const;
  [[nodiscard]] bool selected(int line, int column) const;
  [[nodiscard]] QColor to_color(VTermColor color) const;

  static int on_damage(VTermRect rect, void* self);
  static int on_move_cursor(VTermPos position, VTermPos old_position, int visible, void* self);
  static int on_property(VTermProp property, VTermValue* value, void* self);
  static int on_push_line(int columns, const VTermScreenCell* cells, void* self);
  static int on_pop_line(int columns, VTermScreenCell* cells, void* self);
  static void on_output(const char* bytes, std::size_t length, void* self);

  Pty pty_;
  std::unique_ptr<VTerm, VTermDeleter> vt_;
  VTermScreen* screen_{nullptr};  // appartient à vt_
  VTermScreenCallbacks callbacks_{};
  std::deque<std::vector<VTermScreenCell>> history_;
  std::array<QFont, 4> fonts_;  // normal, gras, italique, gras italique
  qreal cell_width_{0};
  qreal cell_height_{0};
  qreal ascent_{0};
  int rows_{0};
  int columns_{0};
  int scroll_{0};  // lignes d'historique affichées au-dessus de l'écran
  VTermPos cursor_{0, 0};
  bool cursor_visible_{true};
  bool alternate_screen_{false};
  std::optional<std::pair<Cell, Cell>> selection_;
  Cell selection_anchor_;
  QString title_;
  QByteArray title_buffer_;
  QColor background_{20, 24, 38};
  QColor foreground_{242, 244, 248};
  QColor selection_color_{60, 80, 140};
};

}  // namespace opela::terminal
