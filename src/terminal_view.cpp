#include "terminal_view.hpp"

#include <QClipboard>
#include <QFontDatabase>
#include <QFontMetricsF>
#include <QGuiApplication>
#include <QPainter>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <tuple>

namespace opela::terminal {

namespace {
constexpr std::size_t kHistoryLines = 5000;
constexpr qsizetype kTitleBytes = 256;
constexpr int kWheelLines = 3;

TerminalView* view(void* self) { return static_cast<TerminalView*>(self); }

VTermScreenCell blank_cell() {
  VTermScreenCell cell{};
  cell.width = 1;
  cell.fg.type = VTERM_COLOR_DEFAULT_FG;
  cell.bg.type = VTERM_COLOR_DEFAULT_BG;
  return cell;
}

QString cell_text(const VTermScreenCell& cell) {
  QString text;
  for (const std::uint32_t code : cell.chars) {
    if (code == 0 || code > 0x10FFFF) break;  // la 2e moitié d'un caractère large vaut -1
    const auto character = static_cast<char32_t>(code);
    text += QString::fromUcs4(&character, 1);
  }
  return text;
}

VTermModifier vterm_modifiers(Qt::KeyboardModifiers modifiers) {
  int result = VTERM_MOD_NONE;
  if (modifiers.testFlag(Qt::ShiftModifier)) result |= VTERM_MOD_SHIFT;
  if (modifiers.testFlag(Qt::AltModifier)) result |= VTERM_MOD_ALT;
  if (modifiers.testFlag(Qt::ControlModifier)) result |= VTERM_MOD_CTRL;
  return static_cast<VTermModifier>(result);
}

VTermKey vterm_key(int key) {
  switch (key) {
    case Qt::Key_Return:
    case Qt::Key_Enter:
      return VTERM_KEY_ENTER;
    case Qt::Key_Tab:
    case Qt::Key_Backtab:
      return VTERM_KEY_TAB;
    case Qt::Key_Backspace:
      return VTERM_KEY_BACKSPACE;
    case Qt::Key_Escape:
      return VTERM_KEY_ESCAPE;
    case Qt::Key_Up:
      return VTERM_KEY_UP;
    case Qt::Key_Down:
      return VTERM_KEY_DOWN;
    case Qt::Key_Left:
      return VTERM_KEY_LEFT;
    case Qt::Key_Right:
      return VTERM_KEY_RIGHT;
    case Qt::Key_Insert:
      return VTERM_KEY_INS;
    case Qt::Key_Delete:
      return VTERM_KEY_DEL;
    case Qt::Key_Home:
      return VTERM_KEY_HOME;
    case Qt::Key_End:
      return VTERM_KEY_END;
    case Qt::Key_PageUp:
      return VTERM_KEY_PAGEUP;
    case Qt::Key_PageDown:
      return VTERM_KEY_PAGEDOWN;
    default:
      break;
  }
  if (key >= Qt::Key_F1 && key <= Qt::Key_F12) {
    return static_cast<VTermKey>(VTERM_KEY_FUNCTION_0 + (key - Qt::Key_F1 + 1));
  }
  return VTERM_KEY_NONE;
}
}  // namespace

TerminalView::TerminalView(QQuickItem* parent) : QQuickPaintedItem{parent} {
  setFlag(ItemAcceptsInputMethod);
  setAcceptedMouseButtons(Qt::LeftButton);
  setActiveFocusOnTab(true);
  setOpaquePainting(true);

  QFont font = QFontDatabase::systemFont(QFontDatabase::FixedFont);
  font.setPixelSize(14);
  for (std::size_t style = 0; style < fonts_.size(); ++style) {
    fonts_[style] = font;
    fonts_[style].setBold((style & 1U) != 0);
    fonts_[style].setItalic((style & 2U) != 0);
  }
  const QFontMetricsF metrics{font};
  cell_width_ = std::ceil(metrics.horizontalAdvance(u'M'));
  cell_height_ = std::ceil(metrics.height());
  ascent_ = metrics.ascent();

  connect(&pty_, &Pty::received, this, &TerminalView::feed);
  connect(&pty_, &Pty::finished, this, &TerminalView::finished);
  connect(this, &TerminalView::colorsChanged, this, [this] { update(); });
}

void TerminalView::geometryChange(const QRectF& new_geometry, const QRectF& old_geometry) {
  QQuickPaintedItem::geometryChange(new_geometry, old_geometry);
  update_grid();
}

void TerminalView::update_grid() {
  const int columns = static_cast<int>(width() / cell_width_);
  const int rows = static_cast<int>(height() / cell_height_);
  if (columns < 2 || rows < 2 || (columns == columns_ && rows == rows_)) return;
  columns_ = columns;
  rows_ = rows;
  selection_.reset();
  if (!vt_) {
    create_terminal();
  } else {
    vterm_set_size(vt_.get(), rows_, columns_);
    vterm_screen_flush_damage(screen_);
    pty_.resize(rows_, columns_);
  }
  update();
}

void TerminalView::create_terminal() {
  vt_.reset(vterm_new(rows_, columns_));
  vterm_set_utf8(vt_.get(), 1);
  vterm_output_set_callback(vt_.get(), &TerminalView::on_output, this);

  screen_ = vterm_obtain_screen(vt_.get());
  callbacks_.damage = &TerminalView::on_damage;
  callbacks_.movecursor = &TerminalView::on_move_cursor;
  callbacks_.settermprop = &TerminalView::on_property;
  callbacks_.sb_pushline = &TerminalView::on_push_line;
  callbacks_.sb_popline = &TerminalView::on_pop_line;
  vterm_screen_set_callbacks(screen_, &callbacks_, this);
  vterm_screen_enable_altscreen(screen_, 1);
  vterm_screen_reset(screen_, 1);

  if (!pty_.start(rows_, columns_)) {
    QMetaObject::invokeMethod(this, &TerminalView::finished, Qt::QueuedConnection);
  }
}

void TerminalView::feed(const QByteArray& data) {
  selection_.reset();
  vterm_input_write(vt_.get(), data.constData(), static_cast<std::size_t>(data.size()));
  vterm_screen_flush_damage(screen_);
  update();
}

VTermScreenCell TerminalView::cell_at(int line, int column) const {
  VTermScreenCell cell = blank_cell();
  if (line >= 0) {
    vterm_screen_get_cell(screen_, VTermPos{line, column}, &cell);
  } else if (const auto index = static_cast<std::ptrdiff_t>(history_.size()) + line; index >= 0) {
    const auto& stored = history_[static_cast<std::size_t>(index)];
    if (static_cast<std::size_t>(column) < stored.size()) {
      cell = stored[static_cast<std::size_t>(column)];
    }
  }
  return cell;
}

QColor TerminalView::to_color(VTermColor color) const {
  if (VTERM_COLOR_IS_DEFAULT_FG(&color)) return foreground_;
  if (VTERM_COLOR_IS_DEFAULT_BG(&color)) return background_;
  vterm_screen_convert_color_to_rgb(screen_, &color);
  return QColor{color.rgb.red, color.rgb.green, color.rgb.blue};
}

void TerminalView::paint(QPainter* painter) {
  painter->fillRect(boundingRect(), background_);
  if (!vt_) return;

  for (int row = 0; row < rows_; ++row) {
    const int line = row - scroll_;
    for (int column = 0; column < columns_;) {
      const VTermScreenCell cell = cell_at(line, column);
      const int span = std::max<int>(cell.width, 1);
      QColor text_color = to_color(cell.fg);
      QColor fill = to_color(cell.bg);
      if (cell.attrs.reverse != 0) std::swap(text_color, fill);
      if (selected(line, column)) fill = selection_color_;

      const QRectF area{column * cell_width_, row * cell_height_, span * cell_width_,
                        cell_height_};
      if (fill != background_) painter->fillRect(area, fill);
      if (const QString text = cell_text(cell); !text.isEmpty() && cell.attrs.conceal == 0) {
        const std::size_t style =
            (cell.attrs.bold != 0 ? 1U : 0U) | (cell.attrs.italic != 0 ? 2U : 0U);
        painter->setFont(fonts_[style]);
        painter->setPen(text_color);
        painter->drawText(QPointF{area.x(), area.y() + ascent_}, text);
      }
      if (cell.attrs.underline != 0) {
        painter->fillRect(QRectF{area.x(), area.bottom() - 1, area.width(), 1}, text_color);
      }
      if (cell.attrs.strike != 0) {
        painter->fillRect(QRectF{area.x(), area.center().y(), area.width(), 1}, text_color);
      }
      column += span;
    }
  }

  if (cursor_visible_ && cursor_.row + scroll_ < rows_) {
    const QRectF area{cursor_.col * cell_width_, (cursor_.row + scroll_) * cell_height_,
                      cell_width_, cell_height_};
    if (hasActiveFocus()) {
      painter->fillRect(area, foreground_);
      const VTermScreenCell cell = cell_at(cursor_.row, cursor_.col);
      painter->setFont(fonts_[0]);
      painter->setPen(background_);
      painter->drawText(QPointF{area.x(), area.y() + ascent_}, cell_text(cell));
    } else {
      painter->setPen(foreground_);
      painter->drawRect(area.adjusted(0.5, 0.5, -0.5, -0.5));
    }
  }
}

void TerminalView::keyPressEvent(QKeyEvent* event) {
  if (!vt_) return;
  const Qt::KeyboardModifiers modifiers = event->modifiers();
  const bool control = modifiers.testFlag(Qt::ControlModifier);
  const bool shift = modifiers.testFlag(Qt::ShiftModifier);
  event->accept();

  if (control && shift && event->key() == Qt::Key_C) {
    copy_selection();
    return;
  }
  if (control && shift && event->key() == Qt::Key_V) {
    paste();
    return;
  }
  if (shift && (event->key() == Qt::Key_PageUp || event->key() == Qt::Key_PageDown)) {
    scroll_by(event->key() == Qt::Key_PageUp ? rows_ / 2 : -rows_ / 2);
    return;
  }

  if (const VTermKey key = vterm_key(event->key()); key != VTERM_KEY_NONE) {
    VTermModifier mods = vterm_modifiers(modifiers);
    if (event->key() == Qt::Key_Backtab) {
      mods = static_cast<VTermModifier>(mods | VTERM_MOD_SHIFT);
    }
    scroll_ = 0;
    vterm_keyboard_key(vt_.get(), key, mods);
    update();
    return;
  }

  const QString text = event->text();
  const bool alt = modifiers.testFlag(Qt::AltModifier);
  if (text.isEmpty()) {
    event->ignore();  // touche de modification seule
  } else if (const char16_t first = text.front().unicode(); first < 0x20 || first == 0x7f) {
    // Combinaison Ctrl : Qt fournit déjà le caractère de contrôle.
    scroll_ = 0;
    pty_.write((alt ? QByteArrayLiteral("\x1b") : QByteArray{}) + text.toUtf8());
  } else {
    type_text(text, alt ? VTERM_MOD_ALT : VTERM_MOD_NONE);
  }
}

void TerminalView::inputMethodEvent(QInputMethodEvent* event) {
  if (vt_ && !event->commitString().isEmpty()) type_text(event->commitString(), VTERM_MOD_NONE);
  event->accept();
}

void TerminalView::type_text(const QString& text, VTermModifier modifiers) {
  scroll_ = 0;
  for (const char32_t character : text.toStdU32String()) {
    vterm_keyboard_unichar(vt_.get(), static_cast<std::uint32_t>(character), modifiers);
  }
  update();
}

void TerminalView::scroll_by(int lines) {
  scroll_ = std::clamp(scroll_ + lines, 0, static_cast<int>(history_.size()));
  update();
}

void TerminalView::wheelEvent(QWheelEvent* event) {
  const int direction = event->angleDelta().y() > 0 ? 1 : event->angleDelta().y() < 0 ? -1 : 0;
  if (!vt_ || direction == 0) return;
  if (alternate_screen_) {  // éditeurs, pagineurs : pas d'historique, on envoie des flèches
    for (int i = 0; i < kWheelLines; ++i) {
      vterm_keyboard_key(vt_.get(), direction > 0 ? VTERM_KEY_UP : VTERM_KEY_DOWN, VTERM_MOD_NONE);
    }
  } else {
    scroll_by(direction * kWheelLines);
  }
  event->accept();
}

TerminalView::Cell TerminalView::cell_under(const QPointF& position) const {
  const int column = std::clamp(static_cast<int>(position.x() / cell_width_), 0, columns_ - 1);
  const int row = std::clamp(static_cast<int>(position.y() / cell_height_), 0, rows_ - 1);
  return {column, row - scroll_};
}

void TerminalView::mousePressEvent(QMouseEvent* event) {
  forceActiveFocus(Qt::MouseFocusReason);
  if (!vt_) return;
  selection_anchor_ = cell_under(event->position());
  selection_.reset();
  update();
}

void TerminalView::mouseMoveEvent(QMouseEvent* event) {
  if (!vt_) return;
  Cell first = selection_anchor_;
  Cell last = cell_under(event->position());
  if (std::tuple{last.y(), last.x()} < std::tuple{first.y(), first.x()}) std::swap(first, last);
  selection_ = std::pair{first, last};
  update();
}

bool TerminalView::selected(int line, int column) const {
  if (!selection_) return false;
  const auto [first, last] = *selection_;
  const std::tuple position{line, column};
  return position >= std::tuple{first.y(), first.x()} &&
         position <= std::tuple{last.y(), last.x()};
}

void TerminalView::copy_selection() const {
  if (!selection_) return;
  const auto [first, last] = *selection_;
  QStringList lines;
  for (int line = first.y(); line <= last.y(); ++line) {
    QString content;
    for (int column = 0; column < columns_;) {
      const VTermScreenCell cell = cell_at(line, column);
      if (selected(line, column)) {
        const QString text = cell_text(cell);
        content += text.isEmpty() ? QStringLiteral(" ") : text;
      }
      column += std::max<int>(cell.width, 1);
    }
    while (content.endsWith(u' ')) content.chop(1);
    lines << content;
  }
  QGuiApplication::clipboard()->setText(lines.join(u'\n'));
}

void TerminalView::paste() {
  QString text = QGuiApplication::clipboard()->text();
  text.replace(QStringLiteral("\r\n"), QStringLiteral("\r"));
  text.replace(u'\n', u'\r');
  // Retirer les caractères de contrôle : un texte copié ne doit pas pouvoir sortir du mode
  // « collage » et faire exécuter des commandes.
  text.removeIf([](QChar c) {
    return c.category() == QChar::Other_Control && c != u'\r' && c != u'\t';
  });
  if (text.isEmpty()) return;
  scroll_ = 0;
  vterm_keyboard_start_paste(vt_.get());
  pty_.write(text.toUtf8());
  vterm_keyboard_end_paste(vt_.get());
}

void TerminalView::focusInEvent(QFocusEvent* event) {
  QQuickPaintedItem::focusInEvent(event);
  update();
}

void TerminalView::focusOutEvent(QFocusEvent* event) {
  QQuickPaintedItem::focusOutEvent(event);
  update();
}

int TerminalView::on_damage(VTermRect /*rect*/, void* self) {
  view(self)->update();
  return 1;
}

int TerminalView::on_move_cursor(VTermPos position, VTermPos /*old_position*/, int /*visible*/,
                                 void* self) {
  view(self)->cursor_ = position;
  return 1;
}

int TerminalView::on_property(VTermProp property, VTermValue* value, void* self) {
  TerminalView& terminal = *view(self);
  if (property == VTERM_PROP_CURSORVISIBLE) {
    terminal.cursor_visible_ = value->boolean != 0;
  } else if (property == VTERM_PROP_ALTSCREEN) {
    terminal.alternate_screen_ = value->boolean != 0;
    terminal.scroll_ = 0;
  } else if (property == VTERM_PROP_TITLE) {
    const VTermStringFragment& fragment = value->string;
    if (fragment.initial) terminal.title_buffer_.clear();
    const qsizetype room = kTitleBytes - terminal.title_buffer_.size();
    terminal.title_buffer_.append(fragment.str,
                                  std::min(room, static_cast<qsizetype>(fragment.len)));
    if (fragment.final) {
      terminal.title_ = QString::fromUtf8(terminal.title_buffer_);
      emit terminal.titleChanged();
    }
  }
  return 1;
}

int TerminalView::on_push_line(int columns, const VTermScreenCell* cells, void* self) {
  TerminalView& terminal = *view(self);
  terminal.history_.emplace_back(cells, cells + columns);
  if (terminal.history_.size() > kHistoryLines) terminal.history_.pop_front();
  // Garder la même portion affichée quand on remonte dans l'historique.
  if (terminal.scroll_ > 0) {
    terminal.scroll_ =
        std::min(terminal.scroll_ + 1, static_cast<int>(terminal.history_.size()));
  }
  return 1;
}

int TerminalView::on_pop_line(int columns, VTermScreenCell* cells, void* self) {
  TerminalView& terminal = *view(self);
  if (terminal.history_.empty()) return 0;
  const auto& line = terminal.history_.back();
  for (int column = 0; column < columns; ++column) {
    const auto index = static_cast<std::size_t>(column);
    cells[column] = index < line.size() ? line[index] : blank_cell();
  }
  terminal.history_.pop_back();
  terminal.scroll_ = std::min(terminal.scroll_, static_cast<int>(terminal.history_.size()));
  return 1;
}

void TerminalView::on_output(const char* bytes, std::size_t length, void* self) {
  view(self)->pty_.write(QByteArray{bytes, static_cast<qsizetype>(length)});
}

}  // namespace opela::terminal
